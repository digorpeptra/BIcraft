//! L3: the OpenSearch Project, Amazon OpenSearch Service and Elasticsearch connectors of BIcraft's
//! Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["opensearch"]`), it runs `OpenSearchProject.Contents(Server,
//! Port, UseSSL)` and `AmazonOpenSearchService.Contents(Server, Port, UseSSL)` (Microsoft Learn,
//! *OpenSearch Project* and *Amazon OpenSearch Service*), and the connector's later optional
//! `HostnameVerification` and `FetchSize` arguments, over the SQL plugin's REST API ([`client`]):
//!
//! - navigation: the cluster's indexes as one flat list (`SHOW TABLES LIKE %`), `Kind =
//!   "Table"`, as the connector's `Odbc.DataSource` call without hierarchical navigation lists
//!   them;
//! - an index's columns from `DESCRIBE TABLES LIKE` (an `object` field's sub-fields under their
//!   dotted names), its rows from a `SELECT` of the columns read, paged with cursors
//!   (`fetch_size`, then each page's `cursor`), null tests folded into `WHERE` ([`sql`]);
//! - the JDBC types mapped to M types ([`answer`]); a field of a type BIcraft does not read
//!   (`nested`, `geo_point`, `binary`, …) is listed as `any` and refused by its type name when
//!   read.
//!
//! Requests sign in as the source's credential says ([`Credential`]): none (Learn's `NONE`),
//! basic authentication (`BASIC`), or AWS Signature Version 4 (`AWS_SIGV4`, service `es`, the
//! region given with the key or named by the `*.<region>.es.amazonaws.com` host), for both
//! functions, as Learn lists the three for each. Every exchange is bounded in time, bytes, pages
//! and rows. No real cluster has been reached yet: the API is implemented from OpenSearch's
//! public documentation and tested against the fake server of [`fake`]. See
//! `docs/formats/opensearch.md`.
//!
//! Elasticsearch's SQL API is a close dialect of the same REST exchange ([`Dialect`]): another
//! endpoint, another answer shape, double-quoted names. [`elastic`] runs
//! `ElasticSearch.Database(url, keyColumnName)` over this crate's client, answers, statements and
//! source, as the connector `elasticsearch`; with a `keyColumnName`, an index's rows come from
//! the search API instead ([`search`]), whose hits carry each document's `_id`.
//!
//! Role: connect connector

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod answer;
mod client;
pub mod elastic;
pub mod search;
pub mod sql;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    Arg, Chunks, ConnectError, ConnectErrorKind, Connector, NavEntry, RemoteColumn, RemoteQuery, RemoteRows,
    Source,
};

pub use answer::{read_error, read_page, read_page_of};
pub use bicraft_sigv4::AccessKey;
pub use client::{SERVICE, region_of};
pub use elastic::ElasticsearchConnector;

/// The REST dialect a cluster speaks: OpenSearch's SQL plugin or Elasticsearch's SQL API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    OpenSearch,
    Elasticsearch,
}

impl Dialect {
    /// The product name errors start with.
    pub fn product(self) -> &'static str {
        match self {
            Dialect::OpenSearch => "OpenSearch",
            Dialect::Elasticsearch => "Elasticsearch",
        }
    }
}

/// The M function of the OpenSearch Project connector.
pub const FUNCTION: &str = "OpenSearchProject.Contents";
/// The M function of the Amazon OpenSearch Service connector.
pub const AMAZON_FUNCTION: &str = "AmazonOpenSearchService.Contents";

/// The environment variables the engine's default credential and [`Settings::from_env`] read.
pub const USER_ENV: &str = "BICRAFT_OPENSEARCH_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_OPENSEARCH_PASSWORD";
pub const KEY_ID_ENV: &str = "BICRAFT_OPENSEARCH_ACCESS_KEY_ID";
pub const SECRET_ENV: &str = "BICRAFT_OPENSEARCH_SECRET_ACCESS_KEY";
pub const SESSION_TOKEN_ENV: &str = "BICRAFT_OPENSEARCH_SESSION_TOKEN";
pub const REGION_ENV: &str = "BICRAFT_OPENSEARCH_REGION";
pub const CA_FILE_ENV: &str = "BICRAFT_OPENSEARCH_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_OPENSEARCH_TRUST_SERVER_CERTIFICATE";

/// Most indexes listed.
const MAX_LISTING: usize = 100_000;
/// Largest `FetchSize` argument accepted (rows per page).
pub const MAX_FETCH_SIZE: u32 = 10_000;

/// A password. Its `Debug` output hides it; it has no `Display`.
#[derive(Clone)]
pub struct Password(Arc<str>);

impl Password {
    pub fn new(text: &str) -> Self {
        Self(text.into())
    }

    fn text(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(***)")
    }
}

/// How a source signs in: the three authentication kinds of Learn's pages.
#[derive(Debug, Clone)]
pub enum Credential {
    /// `NONE`: no `Authorization` header.
    Anonymous,
    /// `BASIC`: a user name and password.
    Basic { user: String, password: Password },
    /// `AWS_SIGV4`: an access key, signed for `region` (`None`: the region the host names).
    Aws { key: AccessKey, region: Option<String> },
}

impl Credential {
    /// The authentication's name, as `source.credentials` takes it.
    pub fn kind(&self) -> &'static str {
        match self {
            Credential::Anonymous => "anonymous",
            Credential::Basic { .. } => "basic",
            Credential::Aws { .. } => "aws_sigv4",
        }
    }

    /// `message` with the password, secret access key and session token masked.
    pub fn scrub(&self, message: &str) -> String {
        match self {
            Credential::Anonymous => message.to_string(),
            Credential::Basic { password, .. } if !password.text().is_empty() => {
                message.replace(password.text(), "***")
            }
            Credential::Basic { .. } => message.to_string(),
            Credential::Aws { key, .. } => key.scrub(message),
        }
    }

    fn scrub_error(&self, mut e: ConnectError) -> ConnectError {
        e.message = self.scrub(&e.message);
        e
    }
}

/// Where the credential of a server comes from, asked with the server's [`key`] when the first
/// statement runs (`Err`: why there is none, shown to the user).
pub type CredentialProvider = Arc<dyn Fn(&str) -> Result<Credential, String> + Send + Sync>;

/// How the connector connects.
#[derive(Debug, Clone)]
pub struct Settings {
    pub connect_timeout: Duration,
    /// Longest time one statement may take, from its first request to the last byte of its last
    /// page.
    pub request_timeout: Duration,
    /// Accept any server certificate (still encrypted, but not authenticated); the call's
    /// `HostnameVerification = false` sets it for that call.
    pub trust_server_certificate: bool,
    /// Trusted CA certificates (DER) in place of the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest answer of one page (bytes).
    pub max_page_bytes: u64,
    /// Most pages of one statement.
    pub max_pages: usize,
    /// Rows per page when the call gives no `FetchSize` (the SQL plugin's documented default).
    pub fetch_size: u32,
    /// Send a password or an access key over plain HTTP. Off by default and read from no
    /// environment variable; the tests against the plain-HTTP fake server set it.
    pub credentials_over_http: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(10 * 60),
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            max_page_bytes: 64 << 20,
            max_pages: 100_000,
            fetch_size: 1000,
            credentials_over_http: false,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_OPENSEARCH_CA_FILE` (a PEM file of CA certificates) and
    /// `BICRAFT_OPENSEARCH_TRUST_SERVER_CERTIFICATE` (`1`/`true`) applied.
    pub fn from_env() -> Result<Self, String> {
        Self::from_vars(TRUST_ENV, CA_FILE_ENV)
    }

    /// The defaults with the variables `trust_env` and `ca_file_env` applied.
    pub(crate) fn from_vars(trust_env: &str, ca_file_env: &str) -> Result<Self, String> {
        let mut s = Self::default();
        if let Ok(v) = bicraft_env::var(trust_env) {
            s.trust_server_certificate = bicraft_data::wire::flag(&v).unwrap_or(false);
        }
        if let Some(path) = bicraft_env::var_os(ca_file_env).filter(|p| !p.is_empty()) {
            let text = std::fs::read(&path).map_err(|e| format!("{ca_file_env}: {e}"))?;
            s.extra_roots = ureq::tls::parse_pem(&text)
                .filter_map(|item| match item {
                    Ok(ureq::tls::PemItem::Certificate(c)) => Some(c.der().to_vec()),
                    _ => None,
                })
                .collect();
            if s.extra_roots.is_empty() {
                return Err(format!("{ca_file_env}: no certificate in the file"));
            }
        }
        Ok(s)
    }
}

/// The host of the `Server` argument: a host, or a URL whose host is taken (the connector
/// reads `Uri.Parts(Server)[Host]`); a `:port` is dropped (the port is the second argument).
pub fn host(server: &str) -> Result<String, String> {
    let t = server.trim();
    let lower = t.to_ascii_lowercase();
    let t = if lower.starts_with("https://") || lower.starts_with("http://") {
        let rest = t.split_once("://").map_or(t, |(_, r)| r);
        rest.split(['/', '?', '#']).next().unwrap_or(rest)
    } else {
        t.trim_end_matches('/')
    };
    if t.contains('@') {
        return Err("an OpenSearch server is a host or a URL without user information".into());
    }
    bicraft_data::wire::host_port(t, "OpenSearch", 443).map(|(h, _)| h)
}

/// The name credentials and privacy levels key a server by: its host in lower case, whatever
/// the port and scheme.
pub fn key(server: &str) -> String {
    host(server).unwrap_or_else(|_| server.trim().to_ascii_lowercase())
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// What a call asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Call {
    host: String,
    port: u16,
    tls: bool,
    /// `HostnameVerification` (default true).
    verify: bool,
    /// Rows per page.
    fetch_size: Option<u32>,
}

/// The arguments `(Server, Port, UseSSL, optional HostnameVerification, optional FetchSize)`.
fn arguments(function: &str, args: &[Arg], default_fetch: u32) -> Result<Call, ConnectError> {
    if args.len() > 5 {
        return Err(unsupported(format!(
            "{function} takes Server, Port, UseSSL, and optionally HostnameVerification and FetchSize"
        )));
    }
    let host = match args.first() {
        Some(Arg::Text(t)) => host(t).map_err(|m| unsupported(format!("{function}: {m}")))?,
        _ => return Err(unsupported(format!("{function}: the Server must be text"))),
    };
    let port = match args.get(1) {
        Some(Arg::Number(n)) if n.fract() == 0.0 && (1.0..=65535.0).contains(n) => *n as u16,
        _ => {
            return Err(unsupported(format!(
                "{function}: the Port must be a whole number from 1 to 65535 (9200, or 443 for a service domain)"
            )));
        }
    };
    let tls = match args.get(2) {
        Some(Arg::Logical(b)) => *b,
        _ => return Err(unsupported(format!("{function}: UseSSL must be true or false"))),
    };
    let verify = match args.get(3) {
        None | Some(Arg::Null) => true,
        Some(Arg::Logical(b)) => *b,
        Some(_) => {
            return Err(unsupported(format!(
                "{function}: HostnameVerification must be true or false"
            )));
        }
    };
    let fetch_size = match args.get(4) {
        None | Some(Arg::Null) => Some(default_fetch),
        // (0 asks for no pages: the plugin would give the first 10,000 rows, `plugins.query.size_limit`, and say nothing)
        Some(Arg::Number(n)) if *n == -1.0 || *n == 0.0 => Some(default_fetch),
        Some(Arg::Number(n)) if n.fract() == 0.0 && (1.0..=f64::from(MAX_FETCH_SIZE)).contains(n) => {
            Some(*n as u32)
        }
        Some(_) => {
            return Err(unsupported(format!(
                "{function}: FetchSize must be -1 (the default), 0 (no paging) or a whole number up to {MAX_FETCH_SIZE}"
            )));
        }
    };
    Ok(Call {
        host,
        port,
        tls,
        verify,
        fetch_size,
    })
}

/// The OpenSearch connector ([`Connector`] named `opensearch`), both functions.
pub struct OpenSearchConnector {
    credentials: CredentialProvider,
    settings: Settings,
}

impl OpenSearchConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
        }
    }
}

impl Connector for OpenSearchConnector {
    fn name(&self) -> &'static str {
        "opensearch"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION || function == AMAZON_FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if !self.handles(function) {
            return Err(unsupported(format!("`{function}` is not an OpenSearch function")));
        }
        let call = arguments(function, args, self.settings.fetch_size)?;
        let mut settings = self.settings.clone();
        if !call.verify {
            settings.trust_server_certificate = true;
        }
        Ok(Box::new(OpenSearchSource {
            dialect: Dialect::OpenSearch,
            client: client::Client::new(Dialect::OpenSearch, &call.host, call.port, call.tls, &settings),
            key: call.host,
            key_column: None,
            fetch_size: call.fetch_size,
            credentials: Arc::clone(&self.credentials),
            credential: None,
            listing: None,
            tables: HashMap::new(),
        }))
    }
}

/// A field of an index: its column and its JDBC type name.
#[derive(Debug, Clone)]
pub(crate) struct Field {
    column: RemoteColumn,
    os_type: String,
}

/// The navigation tree and queries of one call, in either dialect.
pub(crate) struct OpenSearchSource {
    pub(crate) dialect: Dialect,
    pub(crate) client: client::Client,
    /// The server's [`key`].
    pub(crate) key: String,
    /// Elasticsearch's `keyColumnName`: the column of the documents' identifiers, read through
    /// the search API ([`search`]); `None`: the SQL API.
    pub(crate) key_column: Option<String>,
    pub(crate) fetch_size: Option<u32>,
    pub(crate) credentials: CredentialProvider,
    pub(crate) credential: Option<Credential>,
    pub(crate) listing: Option<Vec<NavEntry>>,
    pub(crate) tables: HashMap<String, Vec<Field>>,
}

fn entry(name: String) -> NavEntry {
    NavEntry {
        name,
        kind: "Table".to_string(),
        leaf: true,
        fields: Vec::new(),
    }
}

/// The field `name` of `index`'s `fields`.
fn find_field(product: &str, fields: &[Field], index: &str, name: &str) -> Result<Field, ConnectError> {
    fields
        .iter()
        .find(|f| f.column.name == name)
        .cloned()
        .ok_or_else(|| {
            ConnectError::new(
                ConnectErrorKind::DataSource,
                format!(
                    "{product}: the index `{index}` has no field `{}`",
                    name.chars().take(200).collect::<String>()
                ),
            )
        })
}

/// The refusal of a field of a type BIcraft does not read.
fn unread(product: &str, f: &Field) -> ConnectError {
    unsupported(format!(
        "{product}: the field `{}` has the type `{}`, which BIcraft does not read; remove the column \
         before loading (Table.RemoveColumns)",
        f.column.name.chars().take(200).collect::<String>(),
        f.os_type.chars().take(64).collect::<String>()
    ))
}

/// The position of the column `name` in a page's schema.
fn position(d: Dialect, schema: &[(String, String)], name: &str) -> Result<usize, ConnectError> {
    schema
        .iter()
        .position(|(n, _)| n.eq_ignore_ascii_case(name))
        .ok_or_else(|| answer::protocol(d, format!("the answer has no {name} column")))
}

impl OpenSearchSource {
    fn credential(&mut self) -> Result<Credential, ConnectError> {
        if let Some(c) = &self.credential {
            return Ok(c.clone());
        }
        let c =
            (self.credentials)(&self.key).map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?;
        if self.dialect == Dialect::Elasticsearch && matches!(c, Credential::Aws { .. }) {
            return Err(ConnectError::new(
                ConnectErrorKind::Credentials,
                "Elasticsearch signs in anonymously or with a user name and password (Basic), the two kinds \
                 Microsoft Learn lists, not with an AWS key",
            ));
        }
        self.credential = Some(c.clone());
        Ok(c)
    }

    /// The text cells of the columns `names` of a metadata statement's rows, at most `max` rows.
    fn texts(&mut self, sql: &str, names: &[&str], max: usize) -> Result<Vec<Vec<String>>, ConnectError> {
        let c = self.credential()?;
        let d = self.dialect;
        let mut at: Vec<usize> = Vec::new();
        let mut out: Vec<Vec<String>> = Vec::new();
        self.client.run(&c, sql, None, &mut |page| {
            if let Some(schema) = &page.schema {
                at = names
                    .iter()
                    .map(|n| position(d, schema, n))
                    .collect::<Result<_, _>>()?;
            }
            if at.is_empty() && !page.rows.is_empty() {
                return Err(answer::protocol(d, "the first page has no schema"));
            }
            for row in &page.rows {
                if out.len() >= max {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("{}: the answer has more than {max} rows", d.product()),
                    ));
                }
                out.push(
                    at.iter()
                        .map(|i| match row.get(*i) {
                            Some(serde_json::Value::String(s)) => s.clone(),
                            _ => String::new(),
                        })
                        .collect(),
                );
            }
            Ok(client::Flow::More)
        })?;
        Ok(out)
    }

    fn index<'p>(&self, path: &'p [String]) -> Result<&'p str, ConnectError> {
        match path {
            [i] => Ok(i),
            _ => Err(unsupported(format!(
                "an {} table is one index of the cluster",
                self.dialect.product()
            ))),
        }
    }

    fn fields(&mut self, index: &str) -> Result<Vec<Field>, ConnectError> {
        if let Some(f) = self.tables.get(index) {
            return Ok(f.clone());
        }
        let statement = sql::describe(self.dialect, index).map_err(unsupported)?;
        let listed: Vec<(String, String)> = match self.dialect {
            Dialect::OpenSearch => self
                .texts(
                    &statement,
                    &["TABLE_NAME", "COLUMN_NAME", "TYPE_NAME"],
                    answer::MAX_COLUMNS,
                )?
                .into_iter()
                .filter_map(|r| match r.as_slice() {
                    [t, c, ty] if t == index && !c.is_empty() => Some((c.clone(), ty.to_ascii_lowercase())),
                    _ => None,
                })
                .collect(),
            // SHOW COLUMNS: `column`, its SQL `type` and its Elasticsearch `mapping`, the type
            // name the SELECT's answer gives
            Dialect::Elasticsearch => self
                .texts(&statement, &["column", "mapping"], answer::MAX_COLUMNS)?
                .into_iter()
                .filter_map(|r| match r.as_slice() {
                    [c, ty] if !c.is_empty() => Some((c.clone(), ty.to_ascii_lowercase())),
                    _ => None,
                })
                .collect(),
        };
        let has_children = |name: &str| {
            listed.iter().any(|(c, _)| {
                c.len() > name.len() && c.starts_with(name) && c.as_bytes().get(name.len()) == Some(&b'.')
            })
        };
        let nested: Vec<&str> = listed
            .iter()
            .filter(|(_, t)| t == "nested")
            .map(|(c, _)| c.as_str())
            .collect();
        let mut out = Vec::new();
        for (name, ty) in &listed {
            // an object field is read through its sub-fields
            if (ty == "object" || ty == "struct") && has_children(name) {
                continue;
            }
            // a nested field's sub-fields flatten its documents into more rows: refused by its type
            let under_nested = nested
                .iter()
                .any(|n| name.starts_with(n) && name.as_bytes().get(n.len()) == Some(&b'.'));
            let os_type = if under_nested {
                "nested".to_string()
            } else {
                ty.clone()
            };
            out.push(Field {
                column: answer::column(name, &os_type),
                os_type,
            });
        }
        if out.is_empty() {
            return Err(ConnectError::new(
                ConnectErrorKind::DataSource,
                format!(
                    "{}: the index `{}` has no fields or does not exist",
                    self.dialect.product(),
                    index.chars().take(200).collect::<String>()
                ),
            ));
        }
        self.tables.insert(index.to_string(), out.clone());
        Ok(out)
    }
}

impl Source for OpenSearchSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(match (path.len(), kind) {
            (0, Some("Table")) => Some(entry(name.to_string())),
            _ => None,
        })
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if !path.is_empty() {
            return Err(unsupported(format!(
                "{} navigation is one level deep (the cluster's indexes)",
                self.dialect.product()
            )));
        }
        if let Some(l) = &self.listing {
            return Ok(l.clone());
        }
        let (statement, name) = sql::tables(self.dialect);
        let rows = self.texts(statement, &[name], MAX_LISTING)?;
        let mut out: Vec<NavEntry> = rows
            .into_iter()
            .filter_map(|r| r.into_iter().next().filter(|n| !n.is_empty()))
            .map(entry)
            .collect();
        out.dedup_by(|a, b| a.name == b.name);
        self.listing = Some(out.clone());
        Ok(out)
    }

    fn may_hold_binary(&self) -> bool {
        true
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let index = self.index(path)?.to_string();
        let fields = self.fields(&index)?;
        let key = match &self.key_column {
            Some(k) => {
                search::clash(k, &fields)?;
                Some(search::key_column(k))
            }
            None => None,
        };
        Ok(key
            .into_iter()
            .chain(fields.into_iter().map(|f| f.column))
            .collect())
    }

    /// With a key column, no filter folds: the search reads the index whole and the evaluator
    /// filters the rows ([`search`]).
    fn folds_filter(&self, _pred: &bicraft_data::connect::Pred) -> bool {
        self.key_column.is_none()
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let mut out = RemoteRows::default();
        self.fetch_chunked(q, max_rows, &mut |chunk| {
            out.columns = chunk.columns;
            out.rows.extend(chunk.rows);
            Ok(())
        })?;
        Ok(out)
    }

    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let index = self.index(&q.table)?.to_string();
        let fields = self.fields(&index)?;
        if let Some(key) = self.key_column.clone() {
            return self.fetch_search(q, &index, fields, &key, max_rows, chunk);
        }
        let d = self.dialect;
        let product = d.product();
        let read: Vec<Field> = match &q.columns {
            None => fields,
            Some(names) => names
                .iter()
                .map(|n| find_field(product, &fields, &index, n))
                .collect::<Result<_, _>>()?,
        };
        if let Some(f) = read.iter().find(|f| answer::unread(&f.column)) {
            return Err(unread(product, f));
        }
        let columns: Vec<RemoteColumn> = read.iter().map(|f| f.column.clone()).collect();
        let mut chunks = Chunks::new(chunk);
        let limit = q.limit.map(|l| usize::try_from(l).unwrap_or(usize::MAX));
        if limit == Some(0) {
            return chunks.finish(columns);
        }
        let names: Vec<String> = read.iter().map(|f| f.column.name.clone()).collect();
        let statement = sql::select(d, q, &index, &names).map_err(unsupported)?;
        let fetch_size = match (self.fetch_size, limit) {
            (Some(f), Some(l)) => Some(u32::try_from(l).map_or(f, |l| f.min(l))),
            (f, _) => f,
        };
        let c = self.credential()?;
        let mut count = 0usize;
        let mut schema_seen = false;
        let r = self.client.run(&c, &statement, fetch_size, &mut |page| {
            if let Some(s) = &page.schema {
                if s.len() != read.len() {
                    return Err(answer::protocol(
                        d,
                        format!(
                            "the answer has {} columns where {} were asked for",
                            s.len(),
                            read.len()
                        ),
                    ));
                }
                schema_seen = true;
            }
            if !schema_seen && !page.rows.is_empty() {
                return Err(answer::protocol(d, "the first page has no schema"));
            }
            for row in page.rows {
                if limit.is_some_and(|l| count >= l) {
                    return Ok(client::Flow::Stop);
                }
                if count >= max_rows {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("{product}: the answer has more than {max_rows} rows"),
                    ));
                }
                if row.len() != read.len() {
                    return Err(answer::protocol(
                        d,
                        "a row has another number of values than the schema",
                    ));
                }
                let mut values = Vec::with_capacity(read.len());
                for (f, v) in read.iter().zip(&row) {
                    values.push(answer::value(f.column.ty, &f.os_type, v).map_err(|m| {
                        answer::protocol(
                            d,
                            format!(
                                "{m} in the field `{}`",
                                f.column.name.chars().take(200).collect::<String>()
                            ),
                        )
                    })?);
                }
                chunks.row(&columns, values)?;
                count = count.saturating_add(1);
            }
            Ok(if limit.is_some_and(|l| count >= l) {
                client::Flow::Stop
            } else {
                client::Flow::More
            })
        });
        r?;
        chunks.finish(columns.clone())
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let index = self.index(&q.table)?.to_string();
        // the search API's pages name a point in time opened when read: no one text to show
        if self.key_column.is_some() {
            return Ok(None);
        }
        let names: Vec<String> = match &q.columns {
            Some(c) => c.clone(),
            None => self.fields(&index)?.into_iter().map(|f| f.column.name).collect(),
        };
        sql::select(self.dialect, q, &index, &names)
            .map(Some)
            .map_err(unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_checked() {
        let t = |s: &str| Arg::Text(s.into());
        let n = Arg::Number;
        let ok = |args: Vec<Arg>| arguments(FUNCTION, &args, 1000);
        let c = ok(vec![
            t("https://Search.example.com:9999/x"),
            n(9200.0),
            Arg::Logical(true),
        ])
        .unwrap();
        assert_eq!(
            c,
            Call {
                host: "search.example.com".into(),
                port: 9200,
                tls: true,
                verify: true,
                fetch_size: Some(1000)
            }
        );
        let c = ok(vec![
            t("localhost"),
            n(9200.0),
            Arg::Logical(false),
            Arg::Logical(false),
            n(0.0),
        ])
        .unwrap();
        // (without pages the plugin gives the first 10,000 rows and says nothing)
        assert_eq!((c.verify, c.fetch_size), (false, Some(1000)));
        assert_eq!(
            ok(vec![t("h"), n(1.0), Arg::Logical(true), Arg::Null, n(50.0)])
                .unwrap()
                .fetch_size,
            Some(50)
        );
        for bad in [
            vec![],
            vec![t("h")],
            vec![t("h"), n(9200.0)],
            vec![t("h"), n(0.0), Arg::Logical(true)],
            vec![t("h"), t("9200"), Arg::Logical(true)],
            vec![t("h"), n(9200.0), t("true")],
            vec![t("h"), n(9200.0), Arg::Logical(true), n(1.0)],
            vec![t("h"), n(9200.0), Arg::Logical(true), Arg::Null, n(-2.0)],
            vec![t("h"), n(9200.0), Arg::Logical(true), Arg::Null, n(1.5)],
            vec![t("h"), n(9200.0), Arg::Logical(true), Arg::Null, n(20000.0)],
            vec![t("user@h"), n(9200.0), Arg::Logical(true)],
            vec![t("a b"), n(9200.0), Arg::Logical(true)],
            vec![
                t("h"),
                n(9200.0),
                Arg::Logical(true),
                Arg::Null,
                Arg::Null,
                Arg::Null,
            ],
        ] {
            assert!(ok(bad.clone()).is_err(), "{bad:?}");
        }
        assert_eq!(key("HTTPS://Search.Example.com:443/"), "search.example.com");
        assert_eq!(format!("{:?}", Password::new("hunter2")), "Password(***)");
    }
}
