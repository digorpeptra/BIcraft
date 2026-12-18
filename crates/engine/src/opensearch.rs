//! The OpenSearch connector of the session (G21): the credentials of OpenSearch Project and
//! Amazon OpenSearch Service clusters, held in memory for the session by `source.credentials
//! {kind: opensearch}` (never written to a file, a journal, a log or an answer), the connector
//! `allow_connectors: ["opensearch"]` registers (`refresh::connectors`), and `source.navigate
//! {kind: opensearch | amazon_opensearch}`.
//!
//! A cluster's credential is looked up by its host (`bicraft_opensearch::key`, whatever the port
//! and scheme): the one entered for the session (anonymous, basic, or an AWS access key and
//! region), else the environment's (`BICRAFT_OPENSEARCH_USER` / `_PASSWORD`, else
//! `BICRAFT_OPENSEARCH_ACCESS_KEY_ID` / `_SECRET_ACCESS_KEY` / `_SESSION_TOKEN` / `_REGION`),
//! else none (anonymous). It is read when the first statement runs. See
//! docs/formats/opensearch.md.
//!
//! Elasticsearch (the same crate's other dialect) is kept apart: its credentials by host from
//! `source.credentials {kind: elasticsearch, url}` (anonymous or basic, Learn's two kinds), else
//! `BICRAFT_ELASTICSEARCH_USER` / `_PASSWORD`, else none; the connector `allow_connectors:
//! ["elasticsearch"]` registers; and `source.navigate {kind: elasticsearch, url, key_column?}`.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_data::{Limits, SourceOptions};
use bicraft_opensearch::{
    AccessKey, Credential, ElasticsearchConnector, OpenSearchConnector, Password, Settings, elastic,
};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Most clusters a session keeps a credential for.
const MAX_SOURCES: usize = 1000;

/// Longest `key_column` of `source.navigate {kind: elasticsearch}` (characters), the connector's
/// bound for `keyColumnName`.
const MAX_KEY_COLUMN: usize = 1024;

/// Credentials by host, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct OpenSearchCredentials(Arc<Mutex<HashMap<String, Credential>>>);

impl std::fmt::Debug for OpenSearchCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "OpenSearchCredentials({n} servers)")
    }
}

impl OpenSearchCredentials {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Credential>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, server: &str, c: Credential) -> Result<(), String> {
        let mut m = self.map();
        let k = bicraft_opensearch::key(server);
        if m.len() >= MAX_SOURCES && !m.contains_key(&k) {
            return Err(format!(
                "credentials are kept for {MAX_SOURCES} OpenSearch servers at most"
            ));
        }
        m.insert(k, c);
        Ok(())
    }

    pub fn clear(&self, server: &str) -> bool {
        self.map().remove(&bicraft_opensearch::key(server)).is_some()
    }

    pub fn get(&self, server: &str) -> Option<Credential> {
        self.map().get(&bicraft_opensearch::key(server)).cloned()
    }

    /// What is stored for `server`, as Data source settings names it.
    pub fn kind(&self, server: &str) -> Option<&'static str> {
        self.get(server).map(|c| c.kind())
    }

    /// The servers a credential is kept for, sorted.
    pub fn servers(&self) -> Vec<String> {
        let mut v: Vec<String> = self.map().keys().cloned().collect();
        v.sort();
        v
    }
}

/// The credential of `host`: the session's, else the environment's, else none.
fn credential(store: &OpenSearchCredentials, host: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(host) {
        return Ok(c);
    }
    let var = |n: &str| bicraft_env::var(n).ok().filter(|v| !v.trim().is_empty());
    if let Some(user) = var(bicraft_opensearch::USER_ENV) {
        return Ok(Credential::Basic {
            user,
            password: Password::new(&var(bicraft_opensearch::PASSWORD_ENV).unwrap_or_default()),
        });
    }
    if let (Some(id), Some(secret)) = (
        var(bicraft_opensearch::KEY_ID_ENV),
        var(bicraft_opensearch::SECRET_ENV),
    ) {
        return Ok(Credential::Aws {
            key: AccessKey::new(
                &id,
                &secret,
                var(bicraft_opensearch::SESSION_TOKEN_ENV).as_deref(),
            )?,
            region: var(bicraft_opensearch::REGION_ENV).map(|r| r.trim().to_ascii_lowercase()),
        });
    }
    Ok(Credential::Anonymous)
}

/// The credential of an Elasticsearch `host`: the session's, else the environment's, else none.
fn elastic_credential(store: &OpenSearchCredentials, host: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(host) {
        return Ok(c);
    }
    let var = |n: &str| bicraft_env::var(n).ok().filter(|v| !v.trim().is_empty());
    Ok(match var(elastic::USER_ENV) {
        Some(user) => Credential::Basic {
            user,
            password: Password::new(&var(elastic::PASSWORD_ENV).unwrap_or_default()),
        },
        None => Credential::Anonymous,
    })
}

/// The Elasticsearch connector of the session.
pub(crate) fn elastic_connector(s: &Session) -> Result<Arc<ElasticsearchConnector>, String> {
    crate::sandbox::require_network(s, "the Elasticsearch connector")?;
    let settings = match &s.elasticsearch_settings {
        Some(st) => st.clone(),
        None => Settings::elasticsearch_from_env()?,
    };
    let store = s.elasticsearch_credentials.clone();
    Ok(Arc::new(ElasticsearchConnector::new(
        Arc::new(move |host: &str| elastic_credential(&store, host)),
        settings,
    )))
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<OpenSearchConnector>, String> {
    crate::sandbox::require_network(s, "the OpenSearch connector")?;
    let settings = match &s.opensearch_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.opensearch_credentials.clone();
    Ok(Arc::new(OpenSearchConnector::new(
        Arc::new(move |host: &str| credential(&store, host)),
        settings,
    )))
}

/// A region name as AWS writes them (`eu-west-3`).
fn region(text: &str) -> Result<String, String> {
    let r = text.trim().to_ascii_lowercase();
    let ok = (1..=64).contains(&r.len())
        && r.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-');
    if ok {
        Ok(r)
    } else {
        Err("`region` must be an AWS region name such as eu-west-3".into())
    }
}

/// A user name and password (`user`, `password?`) for `product`'s Basic sign-in.
fn basic(p: &Value, product: &str) -> Result<Credential, String> {
    let user = str_param(p, "user")?;
    if user.trim().is_empty()
        || user.chars().count() > 255
        || user.contains(':')
        || user.chars().any(char::is_control)
    {
        return Err(format!(
            "`user` must be an {product} user name of 1 to 255 characters, without `:`"
        ));
    }
    let password = match p.get("password") {
        None | Some(Value::Null) => "",
        Some(Value::String(pw)) => pw.as_str(),
        Some(_) => return Err("`password` must be text".into()),
    };
    if password.chars().count() > 1024 || password.chars().any(char::is_control) {
        return Err("`password` is longer than 1024 characters or holds a control character".into());
    }
    Ok(Credential::Basic {
        user: user.to_string(),
        password: Password::new(password),
    })
}

/// `source.credentials {kind: elasticsearch, url, authentication?: anonymous | basic, user?,
/// password?, clear?}`: kept by the URL's host (`url` may be the host alone).
pub(crate) fn elastic_source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "authentication", "user", "password", "clear"])?;
    // the cluster's URL, or its host as Data source settings lists a credential kept by host
    let url = str_param(p, "url")?;
    let host = if url.contains("://") {
        elastic::endpoint(url)?.host
    } else {
        bicraft_opensearch::host(url)?
    };
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.elasticsearch_credentials.clear(&host);
        return Ok(
            json!({"kind": "elasticsearch", "url": url.trim(), "server": host, "stored": false, "cleared": cleared}),
        );
    }
    let authentication = match opt_str(p, "authentication")?.map(str::to_ascii_lowercase) {
        Some(a) => a,
        None if p.get("user").is_some() => "basic".into(),
        None => return Err("give `authentication`: anonymous, or basic (user, password)".into()),
    };
    let c = match authentication.as_str() {
        "anonymous" | "none" => Credential::Anonymous,
        "basic" | "usernamepassword" => basic(p, "Elasticsearch")?,
        other => {
            return Err(format!(
                "unknown `authentication` `{other}` for Elasticsearch (expected anonymous or basic, the two kinds \
                 Microsoft Learn lists)"
            ));
        }
    };
    let kind = c.kind();
    s.elasticsearch_credentials.set(&host, c)?;
    Ok(json!({
        "kind": "elasticsearch",
        "url": url.trim(),
        "server": host,
        "authentication": kind,
        "stored": true,
        "note": "kept in memory for this session only",
    }))
}

/// `source.credentials {kind: opensearch, server, authentication?: anonymous | basic |
/// aws_sigv4, user?, password?, access_key_id?, secret_access_key?, session_token?, region?,
/// clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "server",
            "authentication",
            "user",
            "password",
            "access_key_id",
            "secret_access_key",
            "session_token",
            "region",
            "clear",
        ],
    )?;
    let server = str_param(p, "server")?;
    let host = bicraft_opensearch::host(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.opensearch_credentials.clear(server);
        return Ok(json!({"kind": "opensearch", "server": host, "stored": false, "cleared": cleared}));
    }
    let authentication = match opt_str(p, "authentication")?.map(str::to_ascii_lowercase) {
        Some(a) => a,
        None if p.get("access_key_id").is_some() => "aws_sigv4".into(),
        None if p.get("user").is_some() => "basic".into(),
        None => {
            return Err(
                "give `authentication`: anonymous, basic (user, password) or aws_sigv4 (access_key_id, \
                 secret_access_key, session_token?, region?)"
                    .into(),
            );
        }
    };
    let c = match authentication.as_str() {
        "anonymous" | "none" | "implicit" => Credential::Anonymous,
        "basic" | "usernamepassword" | "database" => basic(p, "OpenSearch")?,
        "aws_sigv4" | "aws" | "key" | "sigv4" => Credential::Aws {
            key: AccessKey::new(
                str_param(p, "access_key_id")?,
                str_param(p, "secret_access_key")?,
                opt_str(p, "session_token")?,
            )?,
            region: opt_str(p, "region")?
                .filter(|r| !r.trim().is_empty())
                .map(region)
                .transpose()?,
        },
        other => {
            return Err(format!(
                "unknown `authentication` `{other}` for OpenSearch (expected anonymous, basic or aws_sigv4, the three \
                 kinds Microsoft Learn lists)"
            ));
        }
    };
    let kind = c.kind();
    s.opensearch_credentials.set(server, c)?;
    Ok(json!({
        "kind": "opensearch",
        "server": host,
        "authentication": kind,
        "stored": true,
        "note": "kept in memory for this session only",
    }))
}

/// `source.navigate {kind: opensearch | amazon_opensearch, server, port?, use_ssl?}`: the
/// cluster's indexes through the OpenSearch connector, each item's `m`
/// `OpenSearchProject.Contents(server, port, use_ssl)` (or `AmazonOpenSearchService.Contents`)
/// then `{[Name, Kind = "Table"]}[Data]`.
pub(crate) fn navigate(s: &Session, p: &Value, amazon: bool) -> Result<Value, String> {
    allow(p, &["kind", "server", "port", "use_ssl"])?;
    let server = str_param(p, "server")?.trim();
    let host = bicraft_opensearch::host(server)?;
    let port = match p.get("port") {
        None | Some(Value::Null) => {
            if amazon {
                443
            } else {
                9200
            }
        }
        Some(v) => v
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or("`port` must be a whole number from 1 to 65535")?,
    };
    let use_ssl = opt_bool(p, "use_ssl")?.unwrap_or(true);
    let (connectors, _) = crate::refresh::connectors(s, &["opensearch".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(crate::get_data::culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let function = if amazon {
        bicraft_opensearch::AMAZON_FUNCTION
    } else {
        bicraft_opensearch::FUNCTION
    };
    let source = bicraft_data::m::navigate::opensearch_source(function, server, port, use_ssl);
    let (items, stopped) = bicraft_data::m::navigate::opensearch(source, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    Ok(json!({
        "kind": if amazon { "amazon_opensearch" } else { "opensearch" },
        "server": host,
        "port": port,
        "use_ssl": use_ssl,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["opensearch"],
    }))
}

/// `source.navigate {kind: elasticsearch, url, key_column?}`: the cluster's indexes through the
/// Elasticsearch connector, each item's `m` `ElasticSearch.Database(url)` (with `key_column`,
/// `ElasticSearch.Database(url, keyColumnName)`) then `{[Name, Kind = "Table"]}[Data]`.
pub(crate) fn elastic_navigate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "key_column"])?;
    let url = str_param(p, "url")?.trim();
    let e = elastic::endpoint(url)?;
    // a blank name reads no identifiers, as an empty keyColumnName (Microsoft Learn)
    let key_column = opt_str(p, "key_column")?.filter(|k| !k.trim().is_empty());
    if key_column.is_some_and(|k| k.chars().count() > MAX_KEY_COLUMN || k.chars().any(char::is_control)) {
        return Err(format!(
            "`key_column` must be a column name of at most {MAX_KEY_COLUMN} characters, with no control character"
        ));
    }
    let (connectors, _) = crate::refresh::connectors(s, &["elasticsearch".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(crate::get_data::culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let source = bicraft_data::m::navigate::elasticsearch_source(url, key_column);
    let (items, stopped) = bicraft_data::m::navigate::elasticsearch(source, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    let mut v = json!({
        "kind": "elasticsearch",
        "url": url,
        "server": e.host,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["elasticsearch"],
    });
    if let Some(k) = key_column {
        v["key_column"] = json!(k);
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_by_host_and_debug() {
        let c = OpenSearchCredentials::default();
        c.set(
            "https://Search.example.com:9200",
            Credential::Basic {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        )
        .unwrap();
        assert_eq!(c.kind("search.example.com"), Some("basic"));
        assert!(!format!("{c:?}").contains("hunter2"));
        assert_eq!(c.servers(), ["search.example.com"]);
        assert!(c.clear("SEARCH.example.com"));
        assert!(c.get("search.example.com").is_none());
        assert!(region("eu-west-3").is_ok() && region("eu west").is_err());
    }
}
