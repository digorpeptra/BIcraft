//! What the connectors over a SQL statement API (`bicraft-databricks`, `bicraft-snowflake`)
//! share outside the wire: the bearer token fetched once and kept per connector, its
//! redaction from messages, the loopback test endpoint, and the typing of an answer's JSON rows.
//! Each crate keeps its API's requests, polling and result format; the SQL text is in
//! [`crate::sql_text`].
//!
//! Role: connect connector

use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteRows, RemoteType, RemoteValue};

/// Where a connector's token comes from, asked once, at the first request.
pub type Provider<T> = Arc<dyn Fn() -> Result<T, String> + Send + Sync>;

/// Tokens kept per host, asked at each request before the [`Provider`].
pub type HostTokens<T> = Arc<dyn Fn(&str) -> Option<T> + Send + Sync>;

/// The token, fetched once from its provider and shared by every client of a connector.
pub struct TokenCell<T> {
    provider: Provider<T>,
    hosts: Option<HostTokens<T>>,
    value: Arc<Mutex<Option<Result<T, String>>>>,
}

impl<T> Clone for TokenCell<T> {
    fn clone(&self) -> Self {
        Self {
            provider: Arc::clone(&self.provider),
            hosts: self.hosts.clone(),
            value: Arc::clone(&self.value),
        }
    }
}

impl<T: Clone> TokenCell<T> {
    /// A cell that asks `provider` at the first request.
    pub fn new(provider: Provider<T>) -> Self {
        Self {
            provider,
            hosts: None,
            value: Arc::new(Mutex::new(None)),
        }
    }

    /// Asks `hosts` for a host's token at each request, before the provider.
    pub fn set_hosts(&mut self, hosts: HostTokens<T>) {
        self.hosts = Some(hosts);
    }

    /// The token of `host`: the one kept for it, else the provider's (asked once).
    pub fn get(&self, host: &str) -> Result<T, ConnectError> {
        if let Some(t) = self.hosts.as_ref().and_then(|f| f(host)) {
            return Ok(t);
        }
        let mut slot = self
            .value
            .lock()
            .map_err(|_| ConnectError::new(ConnectErrorKind::Credentials, "the token store is unusable"))?;
        if slot.is_none() {
            *slot = Some((self.provider)());
        }
        match slot.as_ref() {
            Some(Ok(t)) => Ok(t.clone()),
            Some(Err(why)) => Err(ConnectError::new(ConnectErrorKind::Credentials, why.clone())),
            None => Err(ConnectError::new(ConnectErrorKind::Credentials, "no token")),
        }
    }

    /// The token of `host` if one is kept for it or it was already read (for redaction).
    pub fn peek(&self, host: &str) -> Option<T> {
        if let Some(t) = self.hosts.as_ref().and_then(|f| f(host)) {
            return Some(t);
        }
        self.value.lock().ok()?.as_ref()?.as_ref().ok().cloned()
    }
}

/// `text` with `secret`, should it ever appear, replaced (a secret shorter than 4 characters is
/// left alone).
pub fn redact(text: String, secret: Option<&str>) -> String {
    match secret {
        Some(s) if s.len() >= 4 && text.contains(s) => text.replace(s, "[REDACTED]"),
        _ => text,
    }
}

/// A test endpoint: requests for `host` go to `base` (plain HTTP on a loopback address only).
#[derive(Debug, Clone)]
pub struct TestEndpoint {
    host: String,
    base: String,
}

impl TestEndpoint {
    /// `base` must be `http://127.0.0.1:<port>`, `http://localhost:<port>` or
    /// `https://localhost:<port>`.
    pub fn new(host: &str, base: &str) -> Result<Self, String> {
        let b = base.trim_end_matches('/').to_ascii_lowercase();
        let rest = b
            .strip_prefix("http://127.0.0.1:")
            .or_else(|| b.strip_prefix("http://localhost:"))
            .or_else(|| b.strip_prefix("https://localhost:"))
            .ok_or("a test endpoint must be http://127.0.0.1:<port> or http://localhost:<port>")?;
        if rest.is_empty() || !rest.bytes().all(|c| c.is_ascii_digit()) {
            return Err("a test endpoint must be http://127.0.0.1:<port> or http://localhost:<port>".into());
        }
        Ok(Self {
            host: host.to_ascii_lowercase(),
            base: b,
        })
    }
}

/// The base URL of `host`'s requests, and whether it is a loopback test endpoint.
pub fn base_url(endpoint: Option<&TestEndpoint>, host: &str) -> (String, bool) {
    match endpoint {
        Some(e) if e.host == host => (e.base.clone(), true),
        _ => (format!("https://{host}"), false),
    }
}

/// The first 40 characters of `s`, for messages.
pub fn short(s: &str) -> String {
    match s.char_indices().nth(40) {
        Some((i, _)) => format!("{}…", s.get(..i).unwrap_or(s)),
        None => s.to_string(),
    }
}

/// The JSON rows of an answer as M values, one per column, read by `value`; `product` names the
/// connector in the errors.
pub fn typed_rows(
    product: &str,
    columns: Vec<RemoteColumn>,
    rows: Vec<Vec<Value>>,
    value: impl Fn(&Value, RemoteType) -> Result<RemoteValue, String>,
) -> Result<RemoteRows, ConnectError> {
    typed_rows_after(product, 0, columns, rows, value)
}

/// [`typed_rows`] of a part of a result that `before` rows come before: an error says the row's place in the whole.
pub fn typed_rows_after(
    product: &str,
    before: usize,
    columns: Vec<RemoteColumn>,
    rows: Vec<Vec<Value>>,
    value: impl Fn(&Value, RemoteType) -> Result<RemoteValue, String>,
) -> Result<RemoteRows, ConnectError> {
    let place = |ri: usize| before.saturating_add(ri).saturating_add(1);
    let width = columns.len();
    let mut out_rows = Vec::with_capacity(rows.len());
    for (ri, r) in rows.into_iter().enumerate() {
        if r.len() != width {
            return Err(ConnectError::new(
                ConnectErrorKind::Network,
                format!(
                    "{product}: row {} has {} values for {width} columns",
                    place(ri),
                    r.len()
                ),
            ));
        }
        let mut out = Vec::with_capacity(width);
        for (v, c) in r.iter().zip(&columns) {
            out.push(value(v, c.ty).map_err(|e| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("{product}: column `{}`, row {}: {e}", c.name, place(ri)),
                )
            })?);
        }
        out_rows.push(out);
    }
    Ok(RemoteRows {
        columns,
        rows: out_rows,
    })
}
