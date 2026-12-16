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
//! A non-empty `keyColumnName` is refused: Elastic's SQL documentation gives no way to select a
//! document's identifier (`_id`), and BIcraft reads an index only through the SQL API.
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

/// Where a URL points: its host (lower case), port and scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub tls: bool,
}

/// The cluster a URL names: `http://` or `https://`, a host, an optional port (the scheme's by
/// default), and no path, query, fragment or user information.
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
    if !tail.is_empty() && tail != "/" {
        return Err(
            "BIcraft reads an Elasticsearch URL without a path, query or fragment (https://host:9200)".into(),
        );
    }
    if authority.contains('@') {
        return Err("an Elasticsearch URL has no user information: sign in through the credentials".into());
    }
    let (host, port) = bicraft_data::wire::host_port(authority, "Elasticsearch", if tls { 443 } else { 80 })?;
    Ok(Endpoint { host, port, tls })
}

/// The arguments `(url, optional keyColumnName)`.
fn arguments(args: &[Arg]) -> Result<Endpoint, ConnectError> {
    if args.len() > 2 {
        return Err(unsupported(format!(
            "{FUNCTION} takes a URL and optionally keyColumnName"
        )));
    }
    let e = match args.first() {
        Some(Arg::Text(t)) => endpoint(t).map_err(|m| unsupported(format!("{FUNCTION}: {m}")))?,
        _ => return Err(unsupported(format!("{FUNCTION}: the URL must be text"))),
    };
    match args.get(1) {
        None | Some(Arg::Null) => {}
        Some(Arg::Text(k)) if k.trim().is_empty() => {}
        Some(Arg::Text(k)) => {
            return Err(unsupported(format!(
                "{FUNCTION}: keyColumnName `{}` asks for each document's identifier, which BIcraft cannot read: \
                 Elastic's SQL documentation gives no way to select a document's identifier (_id), and BIcraft \
                 reads an index only through the SQL API; leave keyColumnName out or empty",
                k.chars().take(80).collect::<String>()
            )));
        }
        Some(_) => {
            return Err(unsupported(format!(
                "{FUNCTION}: keyColumnName must be text or null"
            )));
        }
    }
    Ok(e)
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
        let e = arguments(args)?;
        let d = Dialect::Elasticsearch;
        Ok(Box::new(OpenSearchSource {
            dialect: d,
            client: client::Client::new(d, &e.host, e.port, e.tls, &self.settings),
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
                tls: true
            }
        );
        assert_eq!(endpoint("http://[::1]").unwrap().port, 80);
        assert_eq!(endpoint("https://es.example.com").unwrap().port, 443);
        for bad in [
            "es.example.com:9200",
            "ftp://h",
            "https://h/path",
            "https://h?x=1",
            "https://u:p@h",
            "https://",
            "https://h:0",
        ] {
            assert!(endpoint(bad).is_err(), "{bad}");
        }
        let t = |s: &str| Arg::Text(s.into());
        assert!(arguments(&[t("http://h:9200")]).is_ok());
        assert!(arguments(&[t("http://h:9200"), Arg::Null]).is_ok());
        assert!(arguments(&[t("http://h:9200"), t(" ")]).is_ok());
        let e = arguments(&[t("http://h:9200"), t("ID")]).unwrap_err();
        assert!(
            e.message.contains("_id") && e.message.contains("`ID`"),
            "{}",
            e.message
        );
        assert!(arguments(&[t("http://h:9200"), Arg::Number(1.0)]).is_err());
        assert!(arguments(&[]).is_err());
        assert!(arguments(&[t("http://h"), Arg::Null, Arg::Null]).is_err());
    }
}
