//! The Elasticsearch connector of BIcraft's Power Query evaluator (G21): it runs
//! `ElasticSearch.Database(url, optional keyColumnName)` (Microsoft Learn, *Elasticsearch*: a
//! required URL, an optional column name for document identifiers; Anonymous or Basic sign-in)
//! over Elasticsearch's SQL API, through this crate's client, answers, statements and source in
//! [`Dialect::Elasticsearch`]: the index list from `SHOW TABLES` as the navigation table (BIcraft's
//! shape: Learn shows none, and none was compared with Desktop), an index's fields from `SHOW
//! COLUMNS` (an `object` field's sub-fields under their dotted names, a `nested` field and its
//! sub-fields refused by type), its rows from a `SELECT` paged with cursors and closed when a read
//! stops early.
//!
//! A non-empty `keyColumnName` names the column that receives each document's identifier
//! (`_id`), which the SQL API does not give: the index's rows are then read through the search
//! API instead ([`crate::search`]), with the same columns and types plus that one. A URL may
//! carry a path (a cluster behind a proxy prefix): every request goes under it.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_data::connect::{Arg, ConnectError, Connector, Source};

use crate::{CredentialProvider, Dialect, MAX_FETCH_SIZE, OpenSearchSource, Settings, client, unsupported};

/// The M function of the Elasticsearch connector.
pub const FUNCTION: &str = "ElasticSearch.Database";

/// The environment variables the engine's default credential and
/// [`Settings::elasticsearch_from_env`] read.
pub const USER_ENV: &str = "BICRAFT_ELASTICSEARCH_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_ELASTICSEARCH_PASSWORD";
pub const CA_FILE_ENV: &str = "BICRAFT_ELASTICSEARCH_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_ELASTICSEARCH_TRUST_SERVER_CERTIFICATE";

impl Settings {
    /// The defaults with `BICRAFT_ELASTICSEARCH_CA_FILE` and
    /// `BICRAFT_ELASTICSEARCH_TRUST_SERVER_CERTIFICATE` applied.
    pub fn elasticsearch_from_env() -> Result<Self, String> {
        Self::from_vars(TRUST_ENV, CA_FILE_ENV)
    }
}

/// Where a URL points: its host (lower case), port, scheme and path prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    /// The path every request goes under: empty, or `/segment[/segment…]` without a trailing `/`.
    pub prefix: String,
}

/// Longest path prefix accepted (bytes).
const MAX_PREFIX: usize = 1024;

/// The path prefix of a URL's path (`/` alone or nothing: none): segments of letters, digits,
/// `-`, `.`, `_` and `~` only, none empty, `.` or `..`, so a request can only go under it.
fn prefix(path: &str) -> Result<String, String> {
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let ok = trimmed.len() <= MAX_PREFIX
        && trimmed.strip_prefix('/').is_some_and(|rest| {
            rest.split('/').all(|seg| {
                !seg.is_empty()
                    && seg != "."
                    && seg != ".."
                    && seg
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
            })
        });
    if !ok {
        return Err(format!(
            "BIcraft reads an Elasticsearch URL's path as a prefix of segments made of letters, digits,              -, ., _ and ~ (no . or .. segment, no percent-encoding, at most {MAX_PREFIX} bytes):              https://host:9200 or https://host/prefix"
        ));
    }
    Ok(trimmed.to_string())
}

/// The cluster a URL names: `http://` or `https://`, a host, an optional port (the scheme's by
/// default), an optional path prefix ([`prefix`]), and no query, fragment or user information.
pub fn endpoint(url: &str) -> Result<Endpoint, String> {
    let t = url.trim();
    let (tls, rest) = match t.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => (true, rest),
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => (false, rest),
        _ => {
            return Err(format!(
                "`{}` is not an Elasticsearch URL: it starts with https:// or http:// (https://host:9200)",
                t.chars().take(80).collect::<String>()
            ));
        }
    };
    let (authority, tail) = match rest.find(['/', '?', '#']) {
        Some(i) => (rest.get(..i).unwrap_or(rest), rest.get(i..).unwrap_or("")),
        None => (rest, ""),
    };
    if tail.contains(['?', '#']) {
        return Err(
            "BIcraft reads an Elasticsearch URL without a query or fragment (https://host:9200)".into(),
        );
    }
    if authority.contains('@') {
        return Err("an Elasticsearch URL has no user information: sign in through the credentials".into());
    }
    let prefix = prefix(tail)?;
    let (host, port) = bicraft_data::wire::host_port(authority, "Elasticsearch", if tls { 443 } else { 80 })?;
    Ok(Endpoint {
        host,
        port,
        tls,
        prefix,
    })
}

/// Longest `keyColumnName` accepted (characters).
const MAX_KEY_COLUMN: usize = 1024;

/// The arguments `(url, optional keyColumnName)`: the endpoint and the key column's name (none
/// when null or empty: the identifiers are omitted, Microsoft Learn's *Elasticsearch*).
fn arguments(args: &[Arg]) -> Result<(Endpoint, Option<String>), ConnectError> {
    if args.len() > 2 {
        return Err(unsupported(format!(
            "{FUNCTION} takes a URL and optionally keyColumnName"
        )));
    }
    let e = match args.first() {
        Some(Arg::Text(t)) => endpoint(t).map_err(|m| unsupported(format!("{FUNCTION}: {m}")))?,
        _ => return Err(unsupported(format!("{FUNCTION}: the URL must be text"))),
    };
    let key = match args.get(1) {
        None | Some(Arg::Null) => None,
        Some(Arg::Text(k)) if k.trim().is_empty() => None,
        Some(Arg::Text(k)) if k.chars().count() <= MAX_KEY_COLUMN && !k.chars().any(char::is_control) => {
            Some(k.clone())
        }
        Some(_) => {
            return Err(unsupported(format!(
                "{FUNCTION}: keyColumnName must be null or a column name of at most {MAX_KEY_COLUMN} characters"
            )));
        }
    };
    Ok((e, key))
}

/// The Elasticsearch connector ([`Connector`] named `elasticsearch`).
pub struct ElasticsearchConnector {
    credentials: CredentialProvider,
    settings: Settings,
}

impl ElasticsearchConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
        }
    }
}

impl Connector for ElasticsearchConnector {
    fn name(&self) -> &'static str {
        "elasticsearch"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if !self.handles(function) {
            return Err(unsupported(format!(
                "`{function}` is not an Elasticsearch function"
            )));
        }
        let (e, key_column) = arguments(args)?;
        let d = Dialect::Elasticsearch;
        Ok(Box::new(OpenSearchSource {
            dialect: d,
            client: client::Client::new(d, &e.host, e.port, e.tls, &self.settings).with_prefix(&e.prefix),
            key_column,
            key: e.host,
            // the SQL API pages by its own default when no size is sent: always send one
            fetch_size: Some(self.settings.fetch_size.clamp(1, MAX_FETCH_SIZE)),
            credentials: Arc::clone(&self.credentials),
            credential: None,
            listing: None,
            tables: HashMap::new(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_arguments() {
        assert_eq!(
            endpoint("HTTPS://Search.Example.com:9200/").unwrap(),
            Endpoint {
                host: "search.example.com".into(),
                port: 9200,
                tls: true,
                prefix: String::new()
            }
        );
        assert_eq!(endpoint("http://[::1]").unwrap().port, 80);
        assert_eq!(endpoint("https://es.example.com").unwrap().port, 443);
        // a cluster behind a proxy prefix
        assert_eq!(endpoint("https://h/es/v8.x/").unwrap().prefix, "/es/v8.x");
        assert_eq!(endpoint("https://h:9200/a").unwrap().prefix, "/a");
        for bad in [
            "es.example.com:9200",
            "ftp://h",
            "https://h?x=1",
            "https://h/p?x=1",
            "https://h/p#f",
            "https://u:p@h",
            "https://h/p@q",
            "https://",
            "https://h:0",
            "https://h/a/../b",
            "https://h/..",
            "https://h/./a",
            "https://h/a//b",
            "https://h/a%2e%2e",
            "https://h/a b",
        ] {
            assert!(endpoint(bad).is_err(), "{bad}");
        }
        let t = |s: &str| Arg::Text(s.into());
        assert!(arguments(&[t("http://h:9200")]).is_ok());
        assert!(arguments(&[t("http://h:9200"), Arg::Null]).is_ok());
        assert_eq!(arguments(&[t("http://h:9200"), t(" ")]).unwrap().1, None);
        assert_eq!(
            arguments(&[t("http://h:9200"), t("ID")]).unwrap().1.as_deref(),
            Some("ID")
        );
        assert!(arguments(&[t("http://h:9200"), Arg::Number(1.0)]).is_err());
        assert!(arguments(&[t("http://h:9200"), t("a\nb")]).is_err());
        assert!(arguments(&[]).is_err());
        assert!(arguments(&[t("http://h"), Arg::Null, Arg::Null]).is_err());
    }
}
