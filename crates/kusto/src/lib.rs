//! L3: the Azure Data Explorer (Kusto) connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["kusto"]`), it runs the M functions Power BI Desktop writes
//! for Azure Data Explorer (Microsoft Learn, *Azure Data Explorer (Kusto)* connector):
//! `AzureDataExplorer.Contents(cluster, database?, tableOrQuery?, options?)` and
//! `AzureDataExplorer.Databases(cluster, options?)`, and their older names `Kusto.Contents` and
//! `Kusto.Databases`, and `AzureDataExplorer.KqlDatabase(cluster, database?, tableOrQuery?,
//! options?)` for a Microsoft Fabric KQL database (its cluster the database's Query URI, Learn,
//! *KQL Database* connector), over the Kusto REST API ([`client`]), HTTPS unless the caller turns
//! encryption off, with a Microsoft Entra access token the caller provides (this crate never
//! signs in by itself):
//!
//! - navigation: the cluster's databases, then their tables, by `Name` (`.show databases`,
//!   `.show tables`); with a database argument, that database's tables;
//! - a table, or the query the third argument gives (run as given), folded with the later steps
//!   ([`bicraft_data::connect::RemoteQuery`]: columns, row filter, sort, row limit, grouping)
//!   into one KQL query ([`kql`]);
//! - Kusto's types mapped to M types ([`types`]); the service's errors become catchable
//!   `DataSource.Error`s ("Azure Data Explorer: General_BadRequest: …"), a refused token a
//!   credentials error.
//!
//! The answers are read as they arrive, each bounded in time, bytes and rows. No real cluster has
//! been reached yet: the REST API is implemented from Microsoft Learn and tested against the
//! fake server of [`fake`]. See `docs/formats/kusto.md`.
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

mod client;
pub mod kql;
pub mod reply;
pub mod types;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    Arg, Chunks, ConnectError, ConnectErrorKind, Connector, NavEntry, RemoteColumn, RemoteQuery, RemoteRows,
    RemoteValue, Source,
};
use bicraft_data::told::{Asks, Told};
use serde_json::{Map, Value, json};

pub use client::MGMT_BYTES;
pub use reply::{read_answer, read_v1};

/// The environment variables the engine's default token provider and [`Settings::from_env`]
/// read.
pub const TOKEN_ENV: &str = "BICRAFT_KUSTO_TOKEN";
pub const CA_FILE_ENV: &str = "BICRAFT_KUSTO_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_KUSTO_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_KUSTO_ENCRYPT";

/// The M functions this connector runs.
pub const FUNCTIONS: [&str; 5] = [
    "AzureDataExplorer.Contents",
    "AzureDataExplorer.Databases",
    "Kusto.Contents",
    "Kusto.Databases",
    KQL_DATABASE,
];

/// The M function of the KQL Database connector: a Fabric KQL database, named by its Query URI.
pub const KQL_DATABASE: &str = "AzureDataExplorer.KqlDatabase";

/// The HTTPS port, the cluster's default.
pub const DEFAULT_PORT: u16 = 443;

/// Longest token accepted, in bytes.
const MAX_TOKEN: usize = 16 * 1024;

/// A Microsoft Entra access token. Its `Debug` output hides it; it has no `Display`.
#[derive(Clone)]
pub struct Token(Arc<str>);

impl Token {
    /// A token as typed: trimmed, 1 to 16 KiB of visible ASCII (it travels in an HTTP header).
    pub fn new(text: &str) -> Result<Self, String> {
        let t = text.trim();
        if t.is_empty() || t.len() > MAX_TOKEN || !t.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(format!(
                "an Azure Data Explorer access token is 1 to {MAX_TOKEN} visible ASCII characters"
            ));
        }
        Ok(Self(t.into()))
    }

    fn text(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(***)")
    }
}

/// Where the token of a cluster comes from, asked with the cluster's [`key`] when the first
/// request runs (`Err`: why there is none, shown to the user).
pub type TokenProvider = Arc<dyn Fn(&str) -> Result<Token, String> + Send + Sync>;

/// How the connector connects.
#[derive(Debug, Clone)]
pub struct Settings {
    pub connect_timeout: Duration,
    /// Longest time one request may take, its whole answer read (the `Timeout` option of the
    /// query overrides it, and is also sent as the request's `servertimeout`).
    pub command_timeout: Duration,
    /// Connect over HTTPS (the default); false connects over plain HTTP (tests only).
    pub encrypt: bool,
    /// Accept any server certificate (still encrypted, but not authenticated).
    pub trust_server_certificate: bool,
    /// Trusted CA certificates (DER) in place of the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest answer of a query read (bytes).
    pub max_response_bytes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            command_timeout: Duration::from_secs(10 * 60),
            encrypt: true,
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            max_response_bytes: 1 << 30,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_KUSTO_CA_FILE` (a PEM file of CA certificates),
    /// `BICRAFT_KUSTO_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and `BICRAFT_KUSTO_ENCRYPT`
    /// (`0`/`false`: plain HTTP) applied.
    pub fn from_env() -> Result<Self, String> {
        let mut s = Self::default();
        if let Ok(v) = bicraft_env::var(TRUST_ENV) {
            s.trust_server_certificate = bicraft_data::wire::flag(&v).unwrap_or(false);
        }
        if let Ok(v) = bicraft_env::var(ENCRYPT_ENV) {
            s.encrypt =
                bicraft_data::wire::flag(&v).ok_or_else(|| format!("{ENCRYPT_ENV}: expected 1 or 0"))?;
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

/// The host and port of a cluster argument: a URL `https://<cluster>.<region>.kusto.windows.net`
/// (Learn's form) or its host, with an optional `:port` (443 by default) and a trailing `/`; no
/// other path.
pub fn cluster(text: &str) -> Result<(String, u16), String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let t = if lower.starts_with("https://") || lower.starts_with("http://") {
        t.split_once("://").map_or(t, |(_, r)| r)
    } else {
        t
    };
    let t = t.trim_end_matches('/');
    if t.contains(['/', '?', '#', '@']) {
        return Err(format!(
            "`{}` is not an Azure Data Explorer cluster (https://<cluster>.<region>.kusto.windows.net)",
            text.trim().chars().take(80).collect::<String>()
        ));
    }
    bicraft_data::wire::host_port(t, "Azure Data Explorer", DEFAULT_PORT)
}

/// The name tokens and privacy levels key a cluster by: its host in lower case, with `:port`
/// when it is not 443.
pub fn key(text: &str) -> String {
    match cluster(text) {
        Ok((h, DEFAULT_PORT)) => h,
        Ok((h, p)) if h.contains(':') => format!("[{h}]:{p}"),
        Ok((h, p)) => format!("{h}:{p}"),
        Err(_) => text.trim().to_ascii_lowercase(),
    }
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// `d.hh:mm:ss`, a timespan of the request properties.
fn timespan(d: Duration) -> String {
    let s = d.as_secs();
    let (days, h, m, sec) = (s / 86_400, s / 3600 % 24, s / 60 % 60, s % 60);
    if days > 0 {
        format!("{days}.{h:02}:{m:02}:{sec:02}")
    } else {
        format!("{h:02}:{m:02}:{sec:02}")
    }
}

/// What the options record of a connector call sets.
#[derive(Default)]
struct Options {
    /// Request properties of every query.
    properties: Map<String, Value>,
    /// `AdditionalSetStatements`, before every query.
    set_statements: String,
    timeout: Option<Duration>,
    request_prefix: String,
}

/// The options record (Learn's `MaxRows`, `MaxSize`, `NoTruncate`, `AdditionalSetStatements`,
/// `Timeout`, `ClientRequestIdPrefix`, `CaseInsensitive`, `ForceUseContains`).
fn options(function: &str, v: Option<&Arg>) -> Result<Options, ConnectError> {
    let mut o = Options::default();
    let fields = match v {
        None | Some(Arg::Null) => return Ok(o),
        Some(Arg::Record(f)) => f,
        Some(_) => return Err(unsupported(format!("{function}: the options must be a record"))),
    };
    let count = |name: &str, v: &Arg| match v {
        Arg::Number(n) if n.fract() == 0.0 && (0.0..=9.0e15).contains(n) => Ok(*n as i64),
        _ => Err(unsupported(format!("{function}: {name} must be a whole number"))),
    };
    for (name, v) in fields {
        if matches!(v, Arg::Null) {
            continue;
        }
        match name.as_str() {
            "MaxRows" => {
                o.properties
                    .insert("truncationmaxrecords".into(), json!(count(name, v)?));
            }
            "MaxSize" => {
                o.properties
                    .insert("truncationmaxsize".into(), json!(count(name, v)?));
            }
            "NoTruncate" => match v {
                Arg::Logical(true) => {
                    o.properties.insert("notruncation".into(), json!(true));
                }
                Arg::Logical(false) => {}
                _ => {
                    return Err(unsupported(format!(
                        "{function}: NoTruncate must be true or false"
                    )));
                }
            },
            "AdditionalSetStatements" => match v {
                Arg::Text(t) if t.len() <= 64 * 1024 => {
                    let t = t.trim();
                    if !t.is_empty() {
                        o.set_statements = format!(
                            "{}\n",
                            if t.ends_with(';') {
                                t.to_string()
                            } else {
                                format!("{t};")
                            }
                        );
                    }
                }
                _ => {
                    return Err(unsupported(format!(
                        "{function}: AdditionalSetStatements must be text (at most 64 KiB)"
                    )));
                }
            },
            "Timeout" => {
                let d = bicraft_data::wire::duration(function, name, v)?;
                o.timeout = Some(d);
                o.properties.insert(
                    "servertimeout".into(),
                    json!(timespan(d.min(Duration::from_secs(3600)))),
                );
            }
            "ClientRequestIdPrefix" => match v {
                Arg::Text(t) if t.len() <= 200 && t.chars().all(|c| c.is_ascii_graphic()) => {
                    o.request_prefix = t.clone();
                }
                _ => {
                    return Err(unsupported(format!(
                        "{function}: ClientRequestIdPrefix must be text of at most 200 visible ASCII characters"
                    )));
                }
            },
            "CaseInsensitive" => match v {
                Arg::Logical(false) => {}
                _ => {
                    return Err(unsupported(format!(
                        "{function}: CaseInsensitive = true is not supported by bicraft (text compares as M does, case-sensitively)"
                    )));
                }
            },
            // bicraft folds no Text.Contains, so the choice of `has` or `contains` never arises
            "ForceUseContains" => match v {
                Arg::Logical(_) => {}
                _ => {
                    return Err(unsupported(format!(
                        "{function}: ForceUseContains must be true or false"
                    )));
                }
            },
            _ => {
                return Err(unsupported(format!(
                    "{function}: option `{name}` is not supported by bicraft (MaxRows, MaxSize, NoTruncate, \
                     AdditionalSetStatements, Timeout, ClientRequestIdPrefix, CaseInsensitive, ForceUseContains)"
                )));
            }
        }
    }
    Ok(o)
}

/// An optional text argument (null or empty: none).
fn opt_text(function: &str, what: &str, v: Option<&Arg>) -> Result<Option<String>, ConnectError> {
    match v {
        None | Some(Arg::Null) => Ok(None),
        Some(Arg::Text(t)) if t.trim().is_empty() => Ok(None),
        Some(Arg::Text(t)) => Ok(Some(t.clone())),
        Some(_) => Err(unsupported(format!("{function}: the {what} must be text"))),
    }
}

/// The Azure Data Explorer connector ([`Connector`] named `kusto`).
pub struct KustoConnector {
    tokens: TokenProvider,
    settings: Settings,
    told: Option<Told>,
}

impl KustoConnector {
    pub fn new(tokens: TokenProvider, settings: Settings) -> Self {
        Self {
            tokens,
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

impl Connector for KustoConnector {
    fn name(&self) -> &'static str {
        "kusto"
    }

    fn handles(&self, function: &str) -> bool {
        FUNCTIONS.contains(&function)
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let text = match args.first() {
            Some(Arg::Text(t)) => t,
            // Learn's discovery mode finds the KQL databases through Fabric, but not the name the
            // database's Kusto endpoint takes
            None | Some(Arg::Null) if function == KQL_DATABASE => {
                return Err(unsupported(format!(
                    "{function}: give the KQL database's Query URI and its database name; bicraft does not run the discovery mode that lists the KQL databases of your Fabric workspaces"
                )));
            }
            _ => return Err(unsupported(format!("{function}: the cluster must be text"))),
        };
        let (host, port) = cluster(text).map_err(unsupported)?;
        let databases = function.ends_with(".Databases");
        let (database, query, opts) = if databases {
            if args.len() > 2 {
                return Err(unsupported(format!("{function} takes at most 2 arguments")));
            }
            (None, None, options(function, args.get(1))?)
        } else {
            if args.len() > 4 {
                return Err(unsupported(format!("{function} takes at most 4 arguments")));
            }
            let database = opt_text(function, "database", args.get(1))?;
            let query = opt_text(function, "table or query", args.get(2))?;
            if query.is_some() && database.is_none() {
                return Err(unsupported(format!(
                    "{function}: a table or query needs a database"
                )));
            }
            if query.as_ref().is_some_and(|q| q.len() > 1 << 20) {
                return Err(unsupported(format!("{function}: the query is longer than 1 MiB")));
            }
            (database, query, options(function, args.get(3))?)
        };
        let mut settings = self.settings.clone();
        if let Some(t) = opts.timeout {
            settings.command_timeout = t;
        }
        let client = client::Client::new(
            &host,
            port,
            settings.encrypt,
            &settings,
            opts.request_prefix.clone(),
        )?;
        Ok(Box::new(KustoSource {
            client: Arc::new(client),
            key: key(text),
            database,
            query,
            set_statements: opts.set_statements,
            properties: opts.properties,
            tokens: Arc::clone(&self.tokens),
            token: None,
            listings: HashMap::new(),
            tables: HashMap::new(),
            told: self.told.as_ref().map(|t| t.of_call(function, args)),
        }))
    }
}

/// The navigation tree and queries of one connector call.
struct KustoSource {
    client: Arc<client::Client>,
    /// The cluster's [`key`], which the token is asked with.
    key: String,
    /// The database argument: navigation lists its tables.
    database: Option<String>,
    /// The table or query argument: the call is that table.
    query: Option<String>,
    set_statements: String,
    properties: Map<String, Value>,
    tokens: TokenProvider,
    token: Option<Token>,
    listings: HashMap<Vec<String>, Vec<NavEntry>>,
    /// Columns of a table or query by (database, base).
    tables: HashMap<(String, String), Vec<RemoteColumn>>,
    /// What the cluster said to the other sources of the question ([`KustoSource::shared`]).
    told: Option<Asks>,
}

/// Most navigation entries listed.
const MAX_LISTING: usize = 100_000;

fn entry(name: String, kind: &str, leaf: bool) -> NavEntry {
    NavEntry {
        name,
        kind: kind.to_string(),
        leaf,
        fields: Vec::new(),
    }
}

/// The texts of column `name` of a command's answer.
fn texts(rows: &RemoteRows, name: &str) -> Vec<String> {
    let Some(i) = rows.columns.iter().position(|c| c.name == name) else {
        return Vec::new();
    };
    rows.rows
        .iter()
        .filter_map(|r| match r.get(i) {
            Some(RemoteValue::Text(t)) if !t.is_empty() => Some(t.clone()),
            _ => None,
        })
        .collect()
}

impl KustoSource {
    /// The answer of the cluster to `what`: the one another source of the same question had for the same call and account,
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
        let Ok(account) = self.token().map(|t| t.0) else {
            return ask(self);
        };
        told.ask(&account, what, || ask(self))
    }

    fn token(&mut self) -> Result<Token, ConnectError> {
        if let Some(t) = &self.token {
            return Ok(t.clone());
        }
        let t = (self.tokens)(&self.key).map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?;
        self.token = Some(t.clone());
        Ok(t)
    }

    /// The database and the query text of the table at `path`.
    fn base(&self, path: &[String]) -> Result<(String, String), ConnectError> {
        match (&self.query, &self.database, path) {
            (Some(q), Some(db), []) => Ok((db.clone(), q.clone())),
            (None, Some(db), [t]) => Ok((db.clone(), kql::ident(t))),
            (None, None, [db, t]) => Ok((db.clone(), kql::ident(t))),
            _ => Err(unsupported(
                "an Azure Data Explorer table is database, then table",
            )),
        }
    }

    /// Runs the query `text` in `db`, handing each row to `row`.
    fn run(
        &mut self,
        db: &str,
        text: &str,
        max_rows: usize,
        row: &mut reply::RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        let t = self.token()?;
        let csl = format!("{}{text}", self.set_statements);
        self.client.query(&t, db, &csl, &self.properties, max_rows, row)
    }

    fn table_columns(
        &mut self,
        path: &[String],
    ) -> Result<(String, String, Vec<RemoteColumn>), ConnectError> {
        let (db, base) = self.base(path)?;
        let k = (db.clone(), base.clone());
        if let Some(c) = self.tables.get(&k) {
            return Ok((db, base, c.clone()));
        }
        let cols = self.shared(&format!("columns of {k:?}"), |s| {
            s.run(&db, &kql::columns(&base), 0, &mut |_, _| Ok(()))
        })?;
        self.tables.insert(k, cols.clone());
        Ok((db, base, cols))
    }

    /// The database and KQL of a folded query.
    fn select(&mut self, q: &RemoteQuery) -> Result<(String, String), ConnectError> {
        let (db, base, cols) = self.table_columns(&q.table)?;
        let text =
            kql::query(&base, q, &cols).map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))?;
        Ok((db, text))
    }

    fn mgmt(&mut self, db: Option<&str>, csl: &str) -> Result<RemoteRows, ConnectError> {
        let t = self.token()?;
        self.client.mgmt(&t, db, csl, MAX_LISTING)
    }
}

impl Source for KustoSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        if self.query.is_some() {
            return Ok(None);
        }
        let table = matches!(kind, None | Some("Table"));
        Ok(match (self.database.is_some(), path.len()) {
            (true, 0) if table => Some(entry(name.to_string(), "Table", true)),
            (false, 0) if matches!(kind, None | Some("Database")) => {
                Some(entry(name.to_string(), "Database", false))
            }
            (false, 1) if table => Some(entry(name.to_string(), "Table", true)),
            _ => None,
        })
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if let Some(l) = self.listings.get(path) {
            return Ok(l.clone());
        }
        let tables = |s: &mut Self, db: &str| -> Result<Vec<NavEntry>, ConnectError> {
            let names = s.shared(&format!("tables of {db}"), |s| {
                Ok(texts(&s.mgmt(Some(db), kql::TABLES)?, "TableName"))
            })?;
            Ok(names.into_iter().map(|n| entry(n, "Table", true)).collect())
        };
        let out: Vec<NavEntry> = match (self.database.clone(), path) {
            (Some(db), []) => tables(self, &db)?,
            (None, []) => {
                let names = self.shared("databases", |s| {
                    Ok(texts(&s.mgmt(None, kql::DATABASES)?, "DatabaseName"))
                })?;
                names.into_iter().map(|n| entry(n, "Database", false)).collect()
            }
            (None, [db]) => tables(self, db)?,
            _ => {
                return Err(unsupported(
                    "Azure Data Explorer navigation goes two levels deep (database, table)",
                ));
            }
        };
        self.listings.insert(path.to_vec(), out.clone());
        Ok(out)
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.table_columns(path).map(|(_, _, c)| c)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let (db, text) = self.select(q)?;
        let mut rows = Vec::new();
        let columns = self.run(&db, &text, max_rows, &mut |_, r| {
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
        let (db, text) = self.select(q)?;
        let mut chunks = Chunks::new(chunk);
        let r = self.run(&db, &text, max_rows, &mut |cols, row| chunks.row(cols, row));
        chunks.finish(r?)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        self.select(q)
            .map(|(_, text)| Some(format!("{}{text}", self.set_statements)))
    }

    fn folds_sort(&self) -> bool {
        true
    }

    fn folds_group(&self) -> bool {
        true
    }

    fn root_is_table(&self) -> bool {
        self.query.is_some()
    }

    fn root_folds(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_and_options_are_checked() {
        let c = KustoConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let open = |f: &str, args: Vec<Arg>| c.open(f, &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        let n = |x: f64| Arg::Number(x);
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        let contents = "AzureDataExplorer.Contents";
        assert!(open(contents, vec![t("https://help.kusto.windows.net")]).is_ok());
        assert!(
            open(
                "Kusto.Contents",
                vec![
                    t("help.kusto.windows.net/"),
                    t("Samples"),
                    t("StormEvents | take 5")
                ]
            )
            .is_ok()
        );
        assert!(
            open(
                contents,
                vec![
                    t("help.kusto.windows.net"),
                    t("Samples"),
                    Arg::Null,
                    rec(vec![
                        ("MaxRows", n(1000.0)),
                        ("MaxSize", Arg::Null),
                        ("NoTruncate", Arg::Logical(true)),
                        ("AdditionalSetStatements", t("set query_datascope=hotcache")),
                        ("Timeout", Arg::Duration(60_000)),
                        ("ClientRequestIdPrefix", t("pbi;")),
                        ("CaseInsensitive", Arg::Logical(false)),
                        ("ForceUseContains", Arg::Logical(true)),
                    ])
                ]
            )
            .is_ok()
        );
        assert!(
            open(
                "AzureDataExplorer.Databases",
                vec![t("help.kusto.windows.net"), rec(vec![])]
            )
            .is_ok()
        );
        for (f, bad) in [
            (contents, vec![]),
            (contents, vec![n(1.0)]),
            (contents, vec![t("https://help.kusto.windows.net/Samples")]),
            (contents, vec![t("a b")]),
            (contents, vec![t("h"), Arg::Null, t("T")]),
            (contents, vec![t("h"), n(1.0)]),
            (contents, vec![t("h"), t("d"), Arg::Null, t("MaxRows=1")]),
            (
                contents,
                vec![t("h"), t("d"), Arg::Null, rec(vec![("MaxRows", n(-1.0))])],
            ),
            (
                contents,
                vec![
                    t("h"),
                    t("d"),
                    Arg::Null,
                    rec(vec![("CaseInsensitive", Arg::Logical(true))]),
                ],
            ),
            (
                contents,
                vec![t("h"), t("d"), Arg::Null, rec(vec![("Bogus", n(1.0))])],
            ),
            (
                contents,
                vec![t("h"), t("d"), Arg::Null, rec(vec![("Timeout", n(5.0))])],
            ),
            (contents, vec![t("h"), t("d"), Arg::Null, Arg::Null, Arg::Null]),
            ("Kusto.Databases", vec![t("h"), Arg::Null, Arg::Null]),
        ] {
            assert!(open(f, bad.clone()).is_err(), "{f} {bad:?}");
        }
        assert!(c.handles("Kusto.Databases") && !c.handles("AzureDataExplorer.Tables"));
        assert!(
            open(
                KQL_DATABASE,
                vec![t("https://x.z0.kusto.fabric.microsoft.com"), t("Shop")]
            )
            .is_ok()
        );
        for bad in [vec![], vec![Arg::Null, t("Shop")]] {
            let e = c.open(KQL_DATABASE, &bad).err().unwrap();
            assert!(e.message.contains("Query URI"), "{}", e.message);
        }
        assert_eq!(key(" HTTPS://Help.Kusto.Windows.Net/ "), "help.kusto.windows.net");
        assert_eq!(key("127.0.0.1:8080"), "127.0.0.1:8080");
        assert_eq!(format!("{:?}", Token::new("secret").unwrap()), "Token(***)");
        assert!(Token::new("a b").is_err() && Token::new("").is_err());
        assert_eq!(timespan(Duration::from_secs(90_061)), "1.01:01:01");
    }
}
