//! L3: the Amazon Athena connector of BIcraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["amazonathena"]`), it runs `AmazonAthena.Databases(DSN, role?,
//! options?)`, the function of Power Query's Amazon Athena connector (Microsoft Learn, *Amazon
//! Athena*). Power BI Desktop goes through a DSN of Amazon's Athena ODBC driver; BIcraft loads no
//! driver: it reads the DSN's settings ([`dsn`]: region, workgroup, output location, access key)
//! and runs Athena's own API ([`client`]):
//!
//! - navigation as Learn describes it, the data catalogs (`Kind = "Database"`), their databases
//!   (`"Schema"`), then their tables and views (`"Table"`, `"View"`), by `Name` and `Kind`
//!   (*ListDataCatalogs*, *ListDatabases*, *ListTableMetadata*, paged);
//! - a table read by one `SELECT` ([`sql`]: the column selection, row filter, sort and row limit
//!   the evaluator folds) through *StartQueryExecution*, *GetQueryExecution* polled with a
//!   bounded wait (*StopQueryExecution* when it runs out), then *GetQueryResults* paged; Athena's
//!   types mapped to M types, the others refused by name ([`types`]); a failed query's reason is
//!   a catchable `DataSource.Error`.
//!
//! Requests carry AWS Signature Version 4 signatures ([`bicraft_sigv4`]) made with an access key:
//! the one the caller provides for the DSN ([`CredentialProvider`]: Data source settings, the
//! environment), else the DSN's own (`AuthenticationType=IAM Credentials`, `UID`, `PWD`,
//! `SessionToken`). `role`, which Learn ties to Microsoft Entra ID, is refused with that reason,
//! and so is any option (Learn documents none). Every exchange is bounded in time, bytes, pages,
//! polls and rows. No real Athena workgroup has been reached yet: the API is implemented from
//! AWS's public API reference and tested against the fake endpoint of [`fake`]. See
//! `docs/formats/amazon-athena.md`.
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
pub mod dsn;
pub mod sql;
pub mod types;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{
    Arg, Chunks, ConnectError, ConnectErrorKind, Connector, NavEntry, RemoteColumn, RemoteQuery, RemoteRows,
    RemoteValue, Source,
};
use bicraft_data::told::{Asks, Told};
use serde_json::{Value, json};

pub use answer::{read_catalogs, read_databases, read_error, read_results, read_status, read_tables};
pub use bicraft_sigv4::AccessKey;
pub use client::Endpoint;
pub use dsn::Dsn;

use client::{PRODUCT, limit, net};

/// The M function this connector runs.
pub const FUNCTION: &str = "AmazonAthena.Databases";

/// The environment variables the engine's default credential and [`Settings::from_env`] read.
pub const KEY_ID_ENV: &str = "BICRAFT_AMAZON_ATHENA_ACCESS_KEY_ID";
pub const SECRET_ENV: &str = "BICRAFT_AMAZON_ATHENA_SECRET_ACCESS_KEY";
pub const SESSION_TOKEN_ENV: &str = "BICRAFT_AMAZON_ATHENA_SESSION_TOKEN";
pub const ODBC_INI_ENV: &str = "BICRAFT_AMAZON_ATHENA_ODBC_INI";
pub const CA_FILE_ENV: &str = "BICRAFT_AMAZON_ATHENA_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_AMAZON_ATHENA_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_AMAZON_ATHENA_ENCRYPT";

/// The access key the caller has for a DSN, asked with the DSN's [`key`] when the first request
/// runs (`Ok(None)`: the DSN's own key is used; `Err`: why the caller's key is not usable).
pub type CredentialProvider = Arc<dyn Fn(&str) -> Result<Option<AccessKey>, String> + Send + Sync>;

/// How the connector connects.
#[derive(Debug, Clone)]
pub struct Settings {
    pub connect_timeout: Duration,
    /// Longest time one request may take, its whole answer read.
    pub request_timeout: Duration,
    /// Longest wait for a query to finish (polled with GetQueryExecution).
    pub query_timeout: Duration,
    /// The first wait between two polls; it doubles up to [`Settings::max_poll_interval`].
    pub poll_interval: Duration,
    pub max_poll_interval: Duration,
    /// Most GetQueryExecution polls of one query.
    pub max_polls: usize,
    /// HTTPS only (the default); false also accepts an `http://` endpoint (tests, a local server).
    pub encrypt: bool,
    /// Accept any server certificate (still encrypted, but not authenticated).
    pub trust_server_certificate: bool,
    /// Trusted CA certificates (DER) in place of the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// The `odbc.ini` file DSNs are read from, in place of the system's ODBC data sources.
    pub odbc_ini: Option<PathBuf>,
    /// Largest answer of one request (bytes).
    pub max_page_bytes: u64,
    /// Most pages of one listing.
    pub max_listing_pages: usize,
    /// Most pages of one query's results.
    pub max_result_pages: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(5 * 60),
            query_timeout: Duration::from_secs(30 * 60),
            poll_interval: Duration::from_millis(200),
            max_poll_interval: Duration::from_secs(5),
            max_polls: 10_000,
            encrypt: true,
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            odbc_ini: None,
            max_page_bytes: 32 << 20,
            max_listing_pages: 2_000,
            max_result_pages: 1_000_000,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_AMAZON_ATHENA_ODBC_INI` (the `odbc.ini` file to read DSNs
    /// from), `_CA_FILE` (a PEM file of CA certificates), `_TRUST_SERVER_CERTIFICATE` (`1`/`true`)
    /// and `_ENCRYPT` (`0`/`false`: plain HTTP allowed) applied.
    pub fn from_env() -> Result<Self, String> {
        let mut s = Self::default();
        if let Ok(v) = bicraft_env::var(TRUST_ENV) {
            s.trust_server_certificate = bicraft_data::wire::flag(&v).unwrap_or(false);
        }
        if let Ok(v) = bicraft_env::var(ENCRYPT_ENV) {
            s.encrypt =
                bicraft_data::wire::flag(&v).ok_or_else(|| format!("{ENCRYPT_ENV}: expected 1 or 0"))?;
        }
        if let Some(p) = bicraft_env::var_os(ODBC_INI_ENV).filter(|p| !p.is_empty()) {
            s.odbc_ini = Some(PathBuf::from(p));
        }
        if let Some(path) = bicraft_env::var_os(CA_FILE_ENV).filter(|p| !p.is_empty()) {
            let text = std::fs::read(&path).map_err(|e| format!("{CA_FILE_ENV}: {e}"))?;
            s.extra_roots = ureq::tls::parse_pem(&text)
                .filter_map(|item| match item {
                    Ok(ureq::tls::PemItem::Certificate(c)) => Some(c.der().to_vec()),
                    _ => None,
                })
                .collect();
            if s.extra_roots.is_empty() {
                return Err(format!("{CA_FILE_ENV}: no certificate in the file"));
            }
        }
        Ok(s)
    }
}

/// The name credentials and privacy levels key a DSN by: its name trimmed, in lower case (ODBC
/// compares data source names without regard to case).
pub fn key(dsn: &str) -> String {
    dsn.trim().to_ascii_lowercase()
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// The arguments of `AmazonAthena.Databases(DSN, role?, options?)`: the DSN's name.
fn arguments(args: &[Arg]) -> Result<&str, ConnectError> {
    if args.len() > 3 {
        return Err(unsupported(format!(
            "{FUNCTION} takes a DSN, a role and an options record"
        )));
    }
    let dsn = match args.first() {
        Some(Arg::Text(t)) => dsn::check_name(t).map_err(|m| unsupported(format!("{FUNCTION}: {m}")))?,
        _ => return Err(unsupported(format!("{FUNCTION}: the DSN must be text"))),
    };
    match args.get(1) {
        None | Some(Arg::Null) => {}
        Some(Arg::Text(t)) if t.trim().is_empty() => {}
        Some(Arg::Text(_)) => {
            return Err(unsupported(format!(
                "{FUNCTION}: a role is not run by BIcraft: Microsoft Learn ties it to Microsoft Entra ID \
                 authentication, and BIcraft signs with an access key (leave role null)"
            )));
        }
        Some(_) => return Err(unsupported(format!("{FUNCTION}: the role must be text or null"))),
    }
    match args.get(2) {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            if let Some((name, _)) = fields.iter().find(|(_, v)| !matches!(v, Arg::Null)) {
                return Err(unsupported(format!(
                    "{FUNCTION}: the option `{}` is not supported by BIcraft (Microsoft Learn documents none)",
                    name.chars().take(64).collect::<String>()
                )));
            }
        }
        Some(_) => return Err(unsupported(format!("{FUNCTION}: the options must be a record"))),
    }
    Ok(dsn)
}

/// The connector ([`Connector`] named `amazonathena`).
pub struct AthenaConnector {
    credentials: CredentialProvider,
    settings: Settings,
    told: Option<Told>,
}

impl AthenaConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
            told: None,
        }
    }

    /// The connector asking for the tables and their columns only when `told` does not say.
    #[must_use]
    pub fn with_told(mut self, told: Option<Told>) -> Self {
        self.told = told;
        self
    }
}

impl Connector for AthenaConnector {
    fn name(&self) -> &'static str {
        "amazonathena"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if function != FUNCTION {
            return Err(unsupported(format!(
                "`{function}` is not an Amazon Athena function"
            )));
        }
        let name = arguments(args)?;
        let dsn = dsn::read(name, self.settings.odbc_ini.as_deref())
            .map_err(|m| ConnectError::new(ConnectErrorKind::DataSource, format!("{PRODUCT}: {m}")))?;
        let endpoint = match &dsn.endpoint {
            Some(e) => {
                Endpoint::parse(e).map_err(|m| unsupported(format!("{PRODUCT}: the DSN `{name}`: {m}")))?
            }
            None => Endpoint::regional(&dsn.region),
        };
        if !endpoint.tls && self.settings.encrypt {
            return Err(unsupported(format!(
                "{PRODUCT}: the DSN `{name}` names the plain-HTTP endpoint {}; Athena is reached over HTTPS (set \
                 {ENCRYPT_ENV}=0 for a local server)",
                endpoint.origin()
            )));
        }
        let client = client::Client::new(&self.settings, endpoint, &dsn.region);
        Ok(Box::new(AthenaSource {
            client,
            dsn,
            settings: self.settings.clone(),
            credentials: Arc::clone(&self.credentials),
            listings: HashMap::new(),
            tables: HashMap::new(),
            told: self.told.as_ref().map(|t| t.of_call(function, args)),
        }))
    }
}

/// Most navigation entries of one listing.
const MAX_LISTING: usize = 100_000;
/// Items asked per listing page (the API's largest).
const LISTING_PAGE: u32 = 50;
/// Rows asked per GetQueryResults page (the API's largest).
const RESULT_PAGE: usize = 1000;
/// Longest query text the API takes (bytes).
const MAX_QUERY: usize = 262_144;

/// What takes a query's rows, each with the result's columns.
type RowSink<'a> = dyn FnMut(&[RemoteColumn], Vec<RemoteValue>) -> Result<(), ConnectError> + 'a;

/// The navigation tree and queries of one connector call.
struct AthenaSource {
    client: client::Client,
    dsn: Dsn,
    settings: Settings,
    credentials: CredentialProvider,
    listings: HashMap<Vec<String>, Vec<NavEntry>>,
    /// The tables of a database, by `[catalog, database]`.
    tables: HashMap<Vec<String>, Vec<answer::Table>>,
    /// What the service said to the other sources of the question ([`AthenaSource::shared`]).
    told: Option<Asks>,
}

fn entry(name: String, kind: &str, leaf: bool) -> NavEntry {
    NavEntry {
        name,
        kind: kind.to_string(),
        leaf,
        fields: Vec::new(),
    }
}

fn bad_answer(op: &str, m: String) -> ConnectError {
    net(format!("{PRODUCT}: the answer of {op} could not be read: {m}"))
}

impl AthenaSource {
    /// The answer of the service to `what`: the one another source of the same question had for the same call and account,
    /// else that of `ask`.
    fn shared<T: Clone + Send + Sync + 'static>(
        &mut self,
        what: &str,
        ask: impl FnOnce(&mut Self) -> Result<T, ConnectError>,
    ) -> Result<T, ConnectError> {
        let Some(told) = self.told.clone() else {
            return ask(self);
        };
        // (without credentials, `ask` says so)
        let Ok(account) = self.access_key() else {
            return ask(self);
        };
        told.ask(&account, what, || ask(self))
    }

    /// The access key requests are signed with: the caller's for the DSN, else the DSN's.
    fn access_key(&self) -> Result<AccessKey, ConnectError> {
        if let Some(k) = (self.credentials)(&key(&self.dsn.name))
            .map_err(|m| ConnectError::new(ConnectErrorKind::Credentials, format!("{PRODUCT}: {m}")))?
        {
            return Ok(k);
        }
        self.dsn.key.clone().map_err(|why| {
            ConnectError::new(
                ConnectErrorKind::Credentials,
                format!(
                    "{PRODUCT}: no access key: {why}; enter one in Data source settings (source.credentials {{kind: \
                     amazonathena, dsn, access_key_id, secret_access_key, session_token?}}) or set {KEY_ID_ENV} and \
                     {SECRET_ENV}; keys are kept in memory only, never stored"
                ),
            )
        })
    }

    fn call(&self, key: &AccessKey, op: &str, body: &Value) -> Result<Vec<u8>, ConnectError> {
        self.client.call(key, op, body, self.settings.max_page_bytes)
    }

    /// Every page of the listing `op` (`body` without its `NextToken`), each read by `read`.
    fn pages<T>(
        &self,
        op: &str,
        body: Value,
        read: impl Fn(&[u8], usize) -> Result<answer::Page<T>, String>,
    ) -> Result<Vec<T>, ConnectError> {
        let key = self.access_key()?;
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        for _ in 0..self.settings.max_listing_pages {
            let mut b = body.clone();
            if let (Some(t), Some(o)) = (&token, b.as_object_mut()) {
                o.insert("NextToken".into(), json!(t));
            }
            let page =
                read(&self.call(&key, op, &b)?, LISTING_PAGE as usize).map_err(|m| bad_answer(op, m))?;
            out.extend(page.items);
            if out.len() > MAX_LISTING {
                return Err(limit(format!(
                    "{PRODUCT}: {op} lists more than {MAX_LISTING} items"
                )));
            }
            match page.next {
                None => return Ok(out),
                Some(n) if token.as_deref() == Some(n.as_str()) => {
                    return Err(net(format!("{PRODUCT}: {op} gave the same NextToken twice")));
                }
                n => token = n,
            }
        }
        Err(limit(format!(
            "{PRODUCT}: {op} has more than {} pages",
            self.settings.max_listing_pages
        )))
    }

    /// The tables of `[catalog, database]`, listed once.
    fn database_tables(&mut self, catalog: &str, database: &str) -> Result<&[answer::Table], ConnectError> {
        let k = vec![catalog.to_string(), database.to_string()];
        if !self.tables.contains_key(&k) {
            let t = self.shared(&format!("tables of {k:?}"), |s| {
                s.pages(
                    "ListTableMetadata",
                    json!({"CatalogName": catalog, "DatabaseName": database, "MaxResults": LISTING_PAGE,
                           "WorkGroup": s.dsn.workgroup}),
                    answer::read_tables,
                )
            })?;
            self.tables.insert(k.clone(), t);
        }
        Ok(self.tables.get(&k).map_or(&[], Vec::as_slice))
    }

    /// The table at `path` (`[catalog, database, table]`): its names and columns.
    fn table(&mut self, path: &[String]) -> Result<([String; 3], Vec<RemoteColumn>), ConnectError> {
        let [c, d, t] = path else {
            return Err(unsupported("an Amazon Athena table is catalog.database.table"));
        };
        let table = self
            .database_tables(c, d)?
            .iter()
            .find(|x| x.name == *t)
            .ok_or_else(|| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("{PRODUCT}: the table {} was not found", sql::path(&[c, d, t])),
                )
            })?;
        let cols = table.columns.iter().map(|(n, ty)| types::column(n, ty)).collect();
        Ok(([c.clone(), d.clone(), t.clone()], cols))
    }

    fn select(&mut self, q: &RemoteQuery) -> Result<(String, [String; 3]), ConnectError> {
        let (names, cols) = self.table(&q.table)?;
        let [c, d, t] = &names;
        let text = sql::select(q, &sql::path(&[c, d, t]), &cols)
            .map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, format!("{PRODUCT}: {e}")))?;
        Ok((text, names))
    }

    /// Waits for the query `id` to succeed: an error with Athena's reason when it fails, a
    /// network error when it does not finish in time (the query is then stopped).
    fn wait(&self, key: &AccessKey, id: &str) -> Result<(), ConnectError> {
        let start = Instant::now();
        let mut interval = self.settings.poll_interval;
        let stop = || {
            let _ = self.call(key, "StopQueryExecution", &json!({"QueryExecutionId": id}));
        };
        let _stopped = bicraft_env::deadline::TellStopped::new(stop);
        for _ in 0..self.settings.max_polls {
            let bytes = self.call(key, "GetQueryExecution", &json!({"QueryExecutionId": id}))?;
            let s = answer::read_status(&bytes).map_err(|m| bad_answer("GetQueryExecution", m))?;
            let reason = || s.reason.clone().unwrap_or_else(|| "no reason given".into());
            match s.state.as_str() {
                "SUCCEEDED" => return Ok(()),
                "FAILED" => {
                    return Err(ConnectError::new(
                        ConnectErrorKind::DataSource,
                        format!("{PRODUCT}: the query failed: {}", key.scrub(&reason())),
                    ));
                }
                "CANCELLED" => {
                    return Err(ConnectError::new(
                        ConnectErrorKind::DataSource,
                        format!("{PRODUCT}: the query was cancelled: {}", key.scrub(&reason())),
                    ));
                }
                "QUEUED" | "RUNNING" => {}
                other => {
                    return Err(net(format!(
                        "{PRODUCT}: the query is in the unknown state `{}`",
                        other.chars().take(64).collect::<String>()
                    )));
                }
            }
            let left = self.settings.query_timeout.saturating_sub(start.elapsed());
            if left.is_zero() {
                break;
            }
            bicraft_env::deadline::sleep(interval.min(left));
            interval = interval.saturating_mul(2).min(self.settings.max_poll_interval);
        }
        // best effort: the query keeps no warehouse busy once stopped
        stop();
        Err(net(format!(
            "{PRODUCT}: the query did not finish within {} s or {} polls; it was stopped",
            self.settings.query_timeout.as_secs(),
            self.settings.max_polls
        )))
    }

    /// Runs `text` in `[catalog, database]`, handing each row to `row`: the result's columns.
    fn run(
        &self,
        text: &str,
        context: &[String; 3],
        max_rows: usize,
        row: &mut RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        if text.len() > MAX_QUERY {
            return Err(limit(format!(
                "{PRODUCT}: the query is longer than {MAX_QUERY} bytes"
            )));
        }
        let key = self.access_key()?;
        let mut body = json!({
            "QueryString": text,
            "ClientRequestToken": request_token()?,
            "QueryExecutionContext": {"Catalog": context[0], "Database": context[1]},
            "WorkGroup": self.dsn.workgroup,
        });
        if let (Some(loc), Some(o)) = (&self.dsn.output_location, body.as_object_mut()) {
            o.insert("ResultConfiguration".into(), json!({"OutputLocation": loc}));
        }
        let started = self.call(&key, "StartQueryExecution", &body)?;
        let id = answer::read_started(&started).map_err(|m| bad_answer("StartQueryExecution", m))?;
        self.wait(&key, &id)?;
        let mut columns: Option<Vec<RemoteColumn>> = None;
        let mut token: Option<String> = None;
        let mut count = 0usize;
        for _ in 0..self.settings.max_result_pages {
            let mut b = json!({"QueryExecutionId": id, "MaxResults": RESULT_PAGE});
            if let (Some(t), Some(o)) = (&token, b.as_object_mut()) {
                o.insert("NextToken".into(), json!(t));
            }
            let bytes = self.call(&key, "GetQueryResults", &b)?;
            let page =
                answer::read_results(&bytes, RESULT_PAGE).map_err(|m| bad_answer("GetQueryResults", m))?;
            let mut header = false;
            let cols = match &columns {
                Some(c) => c.clone(),
                None => {
                    for (n, ty) in &page.columns {
                        if let Some(why) = types::refused(n, ty) {
                            return Err(ConnectError::new(ConnectErrorKind::DataSource, why));
                        }
                    }
                    let cols: Vec<RemoteColumn> =
                        page.columns.iter().map(|(n, ty)| types::column(n, ty)).collect();
                    // a SELECT's first row repeats the column names
                    header = page.rows.first().is_some_and(|r| {
                        r.len() == cols.len()
                            && r.iter()
                                .zip(&cols)
                                .all(|(v, c)| v.as_deref() == Some(c.name.as_str()))
                    });
                    columns = Some(cols.clone());
                    cols
                }
            };
            for r in page.rows.into_iter().skip(usize::from(header)) {
                if r.len() != cols.len() {
                    return Err(net(format!(
                        "{PRODUCT}: a row has {} values for {} columns",
                        r.len(),
                        cols.len()
                    )));
                }
                count = count.saturating_add(1);
                if count > max_rows {
                    return Err(limit(format!(
                        "{PRODUCT}: the query returns more than {max_rows} rows"
                    )));
                }
                let mut values = Vec::with_capacity(cols.len());
                for (v, c) in r.iter().zip(&cols) {
                    values.push(types::value(v.as_deref(), c.ty).map_err(|m| {
                        ConnectError::new(
                            ConnectErrorKind::DataSource,
                            format!("{PRODUCT}: the column `{}`: {m}", c.name),
                        )
                    })?);
                }
                row(&cols, values)?;
            }
            match page.next {
                None => return Ok(columns.unwrap_or_default()),
                Some(n) if token.as_deref() == Some(n.as_str()) => {
                    return Err(net(format!(
                        "{PRODUCT}: GetQueryResults gave the same NextToken twice"
                    )));
                }
                n => token = n,
            }
        }
        Err(limit(format!(
            "{PRODUCT}: the results have more than {} pages",
            self.settings.max_result_pages
        )))
    }
}

/// A `ClientRequestToken` (32 hex digits from the system's random source): Athena asks callers
/// that are not AWS's SDKs to give one.
fn request_token() -> Result<String, ConnectError> {
    use aws_lc_rs::rand::SecureRandom;
    let mut b = [0u8; 16];
    aws_lc_rs::rand::SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| net(format!("{PRODUCT}: no random bytes for the request token")))?;
    Ok(bicraft_env::encode::hex(&b))
}

impl Source for AthenaSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(match (path.len(), kind) {
            (0, Some("Database")) => Some(entry(name.to_string(), "Database", false)),
            (1, Some("Schema")) => Some(entry(name.to_string(), "Schema", false)),
            (2, Some(k @ ("Table" | "View"))) => Some(entry(name.to_string(), k, true)),
            _ => None,
        })
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if let Some(l) = self.listings.get(path) {
            return Ok(l.clone());
        }
        let out: Vec<NavEntry> = match path {
            [] => self
                .shared("catalogs", |s| {
                    s.pages(
                        "ListDataCatalogs",
                        json!({"MaxResults": LISTING_PAGE, "WorkGroup": s.dsn.workgroup}),
                        answer::read_catalogs,
                    )
                })?
                .into_iter()
                .map(|n| entry(n, "Database", false))
                .collect(),
            [catalog] => self
                .shared(&format!("databases of {catalog}"), |s| {
                    s.pages(
                        "ListDatabases",
                        json!({"CatalogName": catalog, "MaxResults": LISTING_PAGE, "WorkGroup": s.dsn.workgroup}),
                        answer::read_databases,
                    )
                })?
                .into_iter()
                .map(|n| entry(n, "Schema", false))
                .collect(),
            [catalog, database] => self
                .database_tables(catalog, database)?
                .iter()
                .map(|t| entry(t.name.clone(), if t.is_view() { "View" } else { "Table" }, true))
                .collect(),
            _ => {
                return Err(unsupported(
                    "Amazon Athena navigation goes three levels deep (catalog, database, table)",
                ));
            }
        };
        self.listings.insert(path.to_vec(), out.clone());
        Ok(out)
    }

    fn may_hold_binary(&self) -> bool {
        true
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.table(path).map(|(_, c)| c)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let (text, names) = self.select(q)?;
        let mut rows = Vec::new();
        let columns = self.run(&text, &names, max_rows, &mut |_, r| {
            rows.push(r);
            Ok(())
        })?;
        Ok(RemoteRows { columns, rows })
    }

    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let (text, names) = self.select(q)?;
        let mut chunks = Chunks::new(chunk);
        let r = self.run(&text, &names, max_rows, &mut |cols, row| chunks.row(cols, row));
        chunks.finish(r?)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        self.select(q).map(|(t, _)| Some(t))
    }

    fn folds_sort(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_arguments() {
        let t = |s: &str| Arg::Text(s.into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert_eq!(arguments(&[t(" Simba Athena ")]).unwrap(), "Simba Athena");
        assert!(arguments(&[t("d"), Arg::Null, rec(vec![("x", Arg::Null)])]).is_ok());
        for bad in [
            vec![],
            vec![Arg::Null],
            vec![t("a;b")],
            vec![t("d"), t("arn:aws:iam::123456789012:role/r")],
            vec![t("d"), Arg::Null, rec(vec![("Timeout", t("1"))])],
            vec![t("d"), Arg::Null, Arg::Number(1.0)],
            vec![t("d"), Arg::Null, Arg::Null, Arg::Null],
        ] {
            assert!(arguments(&bad).is_err(), "{bad:?}");
        }
        assert_eq!(key(" Simba Athena "), "simba athena");
        assert_eq!(request_token().unwrap().len(), 32);
    }
}
