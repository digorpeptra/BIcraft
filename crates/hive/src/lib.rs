//! L3: the Spark, Impala and Hive LLAP connectors of bicraft's Power Query evaluator, over
//! HiveServer2's `TCLIService` Thrift protocol.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows them (`allow_connectors: ["spark"]`, `["impala"]`, `["hivellap"]`,
//! `["azurehivellap"]`), they run the M functions `ApacheSpark.Tables(server, protocol,
//! options)` and `Impala.Database(server, options)` (Microsoft Learn), and
//! `ApacheHiveLLAP.Database(server, database, thriftTransport, options)` and
//! `AzureHiveLLAP.Database(server, database, options)`, over Thrift's binary protocol
//! ([`thrift`], [`cli`]) on TCP with SASL `PLAIN` sign-in (or, for Impala's anonymous access,
//! bare messages), encrypted with TLS unless the caller turns that off, or over HTTP with basic
//! authentication (`SparkProtocol.HTTP`, Hive LLAP's HTTP transport, Azure HDInsight) ([`conn`]):
//!
//! - navigation: the databases and their tables and views (`Name`, `Kind` `Database`, for
//!   Impala `Schema`, then `Table`/`View`), for Spark a flat list (`Name` `schema.table`, the
//!   bare table name in `default`, `Schema`, `Item`, `Kind`),
//!   for Hive LLAP the tables and views of the call's database (`Name`, `Kind`);
//! - the folded query of a table ([`bicraft_data::connect::RemoteQuery`]: columns, row filter,
//!   sort, row limit, grouping, left joins) as one `SELECT` ([`sql`]); `Value.NativeQuery` on
//!   the connector call's root runs a statement as written;
//! - HiveServer2's types mapped to M types ([`types`]); server errors become catchable
//!   `DataSource.Error`s ("Spark: error 10001 (42S02): …"), a refused sign-in a credentials
//!   error.
//!
//! Network access goes only to the server the query names. The credentials come from a
//! [`CredentialProvider`] the caller supplies, asked when the first connection opens; they are
//! never logged, displayed or written. No real cluster has been reached yet: the protocol is
//! implemented from the public Thrift IDL and specifications and tested against the fake server
//! of [`fake`]. See `docs/formats/hiveserver2.md`.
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

pub mod cli;
pub mod conn;
pub mod server;
pub mod sql;
pub mod thrift;
pub mod types;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bicraft_data::connect::{
    Arg, Chunks, ConnectError, ConnectErrorKind, Connector, Literal, NativeQuery, NavEntry, Pred,
    RemoteColumn, RemoteQuery, RemoteRows, RemoteType, Source,
};
use bicraft_data::told::{Asks, Told};
use bicraft_data::wire::tls::Product;
use rustls::ClientConfig;

use crate::conn::{Conn, HttpTls, Transport};
use crate::server::Server;

pub use bicraft_data::wire::tls::pem_certificates;

/// The connectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Spark,
    Impala,
    /// `ApacheHiveLLAP.Database`.
    HiveLlap,
    /// `AzureHiveLLAP.Database` (Azure HDInsight Interactive Query).
    AzureHiveLlap,
}

impl Flavor {
    pub const ALL: [Flavor; 4] = [
        Flavor::Spark,
        Flavor::Impala,
        Flavor::HiveLlap,
        Flavor::AzureHiveLlap,
    ];

    /// The name the caller allows it by.
    pub fn name(self) -> &'static str {
        match self {
            Flavor::Spark => "spark",
            Flavor::Impala => "impala",
            Flavor::HiveLlap => "hivellap",
            Flavor::AzureHiveLlap => "azurehivellap",
        }
    }

    /// The M function it runs.
    pub fn function(self) -> &'static str {
        match self {
            Flavor::Spark => SPARK_FUNCTION,
            Flavor::Impala => IMPALA_FUNCTION,
            Flavor::HiveLlap => HIVE_LLAP_FUNCTION,
            Flavor::AzureHiveLlap => AZURE_HIVE_LLAP_FUNCTION,
        }
    }

    /// The product in messages.
    pub fn product(self) -> &'static str {
        match self {
            Flavor::Spark => "Spark",
            Flavor::Impala => "Impala",
            Flavor::HiveLlap => "Hive LLAP",
            Flavor::AzureHiveLlap => "Azure HDInsight Interactive Query",
        }
    }

    /// The prefix of its environment variables.
    pub fn env(self) -> &'static str {
        match self {
            Flavor::Spark => "BICRAFT_SPARK",
            Flavor::Impala => "BICRAFT_IMPALA",
            Flavor::HiveLlap => "BICRAFT_HIVELLAP",
            Flavor::AzureHiveLlap => "BICRAFT_AZUREHIVELLAP",
        }
    }

    /// Whether the call names a database (the Hive LLAP functions).
    pub fn has_database(self) -> bool {
        matches!(self, Flavor::HiveLlap | Flavor::AzureHiveLlap)
    }

    /// `BICRAFT_SPARK_USER`, …
    pub fn env_var(self, suffix: &str) -> String {
        format!("{}_{suffix}", self.env())
    }
}

/// The environment prefix of a product name (TLS errors).
pub(crate) fn env_prefix(product: &str) -> &'static str {
    Flavor::ALL
        .iter()
        .find(|f| f.product() == product)
        .map_or(Flavor::Spark.env(), |f| f.env())
}

/// The M functions.
pub const SPARK_FUNCTION: &str = "ApacheSpark.Tables";
pub const IMPALA_FUNCTION: &str = "Impala.Database";
pub const HIVE_LLAP_FUNCTION: &str = "ApacheHiveLLAP.Database";
pub const AZURE_HIVE_LLAP_FUNCTION: &str = "AzureHiveLLAP.Database";

/// `SparkProtocol.Standard` and `SparkProtocol.HTTP` (Microsoft Learn, Spark connector).
pub const PROTOCOL_STANDARD: f64 = 0.0;
pub const PROTOCOL_HTTP: f64 = 2.0;
/// `ApacheHiveLLAP.Database`'s `thriftTransport`: `HiveProtocol.Standard` (TCP) and
/// `HiveProtocol.HTTP`, 1 and 2 in Power BI Desktop 2.160.1233.0's shared environment, whose
/// parameter type allows only those two (docs/formats/hiveserver2.md).
pub const THRIFT_TRANSPORT_STANDARD: f64 = 1.0;
pub const THRIFT_TRANSPORT_HTTP: f64 = 2.0;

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

/// A user name and its password.
#[derive(Debug, Clone)]
pub struct Credential {
    pub user: String,
    pub password: Password,
}

/// Where the credentials of a server come from, asked with the server text of the query when a
/// connection opens: `Ok(None)` is anonymous access (Impala only); `Err`: why there are none,
/// shown to the user.
pub type CredentialProvider = Arc<dyn Fn(&str) -> Result<Option<Credential>, String> + Send + Sync>;

/// How a connector connects.
#[derive(Debug, Clone)]
pub struct Settings {
    pub connect_timeout: Duration,
    /// Longest wait for a query (`CommandTimeout` overrides it).
    pub command_timeout: Duration,
    /// Encrypt the connection with TLS (the default); false connects without it.
    pub encrypt: bool,
    /// Accept any server certificate (still encrypted, but not authenticated).
    pub trust_server_certificate: bool,
    /// More trusted CA certificates (DER): beside the bundled roots on TCP, in their place for
    /// HTTP.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest reply read (bytes).
    pub max_reply_bytes: usize,
    /// Rows asked for by each fetch (`BatchSize` overrides it).
    pub batch_size: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            command_timeout: Duration::from_secs(10 * 60),
            encrypt: true,
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            max_reply_bytes: 512 << 20,
            batch_size: 10_000,
        }
    }
}

impl Settings {
    /// The defaults with `{prefix}_CA_FILE` (a PEM file of CA certificates),
    /// `{prefix}_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and `{prefix}_ENCRYPT` (`0`/`false`: no
    /// TLS) applied, the prefix `BICRAFT_SPARK` or `BICRAFT_IMPALA`.
    pub fn from_env(flavor: Flavor) -> Result<Self, String> {
        let mut s = Self::default();
        let trust = flavor.env_var("TRUST_SERVER_CERTIFICATE");
        if let Ok(v) = bicraft_env::var(&trust) {
            s.trust_server_certificate = bicraft_data::wire::flag(&v).unwrap_or(false);
        }
        let encrypt = flavor.env_var("ENCRYPT");
        if let Ok(v) = bicraft_env::var(&encrypt) {
            s.encrypt = bicraft_data::wire::flag(&v).ok_or_else(|| format!("{encrypt}: expected 1 or 0"))?;
        }
        let ca = flavor.env_var("CA_FILE");
        if let Some(path) = bicraft_env::var_os(&ca).filter(|p| !p.is_empty()) {
            let text = std::fs::read(&path).map_err(|e| format!("{ca}: {e}"))?;
            s.extra_roots = pem_certificates(&text).map_err(|e| format!("{ca}: {e}"))?;
        }
        Ok(s)
    }
}

/// The Spark or Impala connector ([`Connector`] named `spark` or `impala`).
pub struct HiveConnector {
    flavor: Flavor,
    credentials: CredentialProvider,
    settings: Settings,
    tls: Mutex<Option<Arc<ClientConfig>>>,
    told: Option<Told>,
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

impl HiveConnector {
    pub fn new(flavor: Flavor, credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            flavor,
            credentials,
            settings,
            tls: Mutex::new(None),
            told: None,
        }
    }

    /// The connector asking for the tables and their columns only when `told` does not say.
    #[must_use]
    pub fn with_told(mut self, told: Option<Told>) -> Self {
        self.told = told;
        self
    }

    fn product(&self) -> Product {
        Product {
            name: self.flavor.product(),
            env: self.flavor.env(),
        }
    }
}

/// The options every function takes (`CommandTimeout`, `ConnectionTimeout`), Spark's and
/// Impala's `Implementation`, and Spark's.
fn read_options(
    flavor: Flavor,
    options: Option<&Arg>,
    settings: &mut Settings,
    http: bool,
) -> Result<bool, ConnectError> {
    let function = flavor.function();
    let mut hierarchical = flavor == Flavor::Impala;
    match options {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            for (name, v) in fields {
                match (flavor, name.as_str(), v) {
                    // Desktop's dialogs write every option, null when left empty
                    // (docs/formats/desktop-connectors.md)
                    (_, "CommandTimeout" | "ConnectionTimeout", Arg::Null) => {}
                    (_, "CommandTimeout", v) => {
                        settings.command_timeout = bicraft_data::wire::duration(function, name, v)?
                    }
                    (_, "ConnectionTimeout", v) => {
                        settings.connect_timeout = bicraft_data::wire::duration(function, name, v)?
                    }
                    (Flavor::Spark | Flavor::Impala, "Implementation", Arg::Null) => {}
                    (Flavor::Spark, "Implementation", Arg::Text(t)) if t.trim() == "2.0" && !http => {
                        return Err(unsupported(format!(
                            "{function}: Implementation \"2.0\" needs the HTTP protocol (SparkProtocol.HTTP)"
                        )));
                    }
                    (Flavor::Spark | Flavor::Impala, "Implementation", Arg::Text(t))
                        if matches!(t.trim(), "1.0" | "2.0") => {}
                    (Flavor::Spark | Flavor::Impala, "Implementation", _) => {
                        return Err(unsupported(format!(
                            "{function}: Implementation must be \"1.0\" or \"2.0\""
                        )));
                    }
                    (Flavor::Spark, "BatchSize", Arg::Null) => {}
                    (Flavor::Spark, "BatchSize", Arg::Number(n))
                        if n.fract() == 0.0 && (1.0..=100_000.0).contains(n) =>
                    {
                        settings.batch_size = *n as i64;
                    }
                    (Flavor::Spark, "BatchSize", _) => {
                        return Err(unsupported(format!(
                            "{function}: BatchSize must be a whole number from 1 to 100000"
                        )));
                    }
                    (Flavor::Spark, "HierarchicalNavigation", Arg::Null) => {}
                    (Flavor::Spark, "HierarchicalNavigation", Arg::Logical(b)) => hierarchical = *b,
                    (Flavor::Spark, "HierarchicalNavigation", _) => {
                        return Err(unsupported(format!(
                            "{function}: HierarchicalNavigation must be a logical value"
                        )));
                    }
                    (_, n, _) => {
                        return Err(unsupported(format!(
                            "{function}: option `{n}` is not supported by bicraft"
                        )));
                    }
                }
            }
        }
        Some(_) => return Err(unsupported(format!("{function}: the options must be a record"))),
    }
    Ok(hierarchical)
}

impl Connector for HiveConnector {
    fn name(&self) -> &'static str {
        self.flavor.name()
    }

    fn handles(&self, function: &str) -> bool {
        function == self.flavor.function()
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let product = self.flavor.product();
        let server_text = match args.first() {
            Some(Arg::Text(t)) => t.clone(),
            _ => return Err(unsupported(format!("{function}: the server must be text"))),
        };
        let mut database = None;
        let (http, options) = match self.flavor {
            Flavor::Spark => {
                let http = match args.get(1) {
                    Some(Arg::Number(n)) if *n == PROTOCOL_STANDARD => false,
                    Some(Arg::Number(n)) if *n == PROTOCOL_HTTP => true,
                    _ => {
                        return Err(unsupported(format!(
                            "{function}: the protocol must be SparkProtocol.Standard (0) or SparkProtocol.HTTP (2)"
                        )));
                    }
                };
                if args.len() > 3 {
                    return Err(unsupported(format!("{function} takes at most 3 arguments")));
                }
                (http, args.get(2))
            }
            Flavor::Impala => {
                if args.len() > 2 {
                    return Err(unsupported(format!("{function} takes at most 2 arguments")));
                }
                (false, args.get(1))
            }
            Flavor::HiveLlap | Flavor::AzureHiveLlap => {
                database = match args.get(1) {
                    Some(Arg::Text(d)) if !d.trim().is_empty() => Some(d.trim().to_string()),
                    _ => return Err(unsupported(format!("{function}: the database must be text"))),
                };
                if self.flavor == Flavor::AzureHiveLlap {
                    if args.len() > 3 {
                        return Err(unsupported(format!("{function} takes at most 3 arguments")));
                    }
                    (true, args.get(2))
                } else {
                    let http = match args.get(2) {
                        Some(Arg::Number(n)) if *n == THRIFT_TRANSPORT_STANDARD => false,
                        Some(Arg::Number(n)) if *n == THRIFT_TRANSPORT_HTTP => true,
                        _ => {
                            return Err(unsupported(format!(
                                "{function}: the Thrift transport must be HiveProtocol.Standard (1) or HiveProtocol.HTTP (2)"
                            )));
                        }
                    };
                    if args.len() > 4 {
                        return Err(unsupported(format!("{function} takes at most 4 arguments")));
                    }
                    (http, args.get(3))
                }
            }
        };
        let server = match (self.flavor, http) {
            (Flavor::AzureHiveLlap, _) => server::parse_http_at(
                &server_text,
                product,
                server::AZURE_HIVE_LLAP_PORT,
                server::AZURE_HTTP_PATH,
            ),
            (Flavor::HiveLlap, true) => server::parse_http_at(
                &server_text,
                product,
                server::HIVE_LLAP_HTTP_PORT,
                server::HTTP_PATH,
            ),
            (_, true) => server::parse_http(&server_text, product),
            (Flavor::Spark, false) => server::parse_tcp(&server_text, product, server::SPARK_PORT),
            (Flavor::Impala, false) => server::parse_tcp(&server_text, product, server::IMPALA_PORT),
            (Flavor::HiveLlap, false) => server::parse_tcp(&server_text, product, server::HIVE_LLAP_PORT),
        }
        .map_err(unsupported)?;
        let mut settings = self.settings.clone();
        let hierarchical = read_options(self.flavor, options, &mut settings, http)?;
        let tls = if settings.encrypt && !http {
            Some(self.product().cached_config(
                &self.tls,
                &settings.extra_roots,
                settings.trust_server_certificate,
            )?)
        } else {
            None
        };
        Ok(Box::new(HiveSource {
            flavor: self.flavor,
            server,
            server_text,
            http,
            hierarchical,
            database,
            query: None,
            tls,
            settings,
            credentials: Arc::clone(&self.credentials),
            conn: None,
            listing: HashMap::new(),
            schemas: None,
            tables: HashMap::new(),
            told: self.told.as_ref().map(|t| t.of_call(function, args)),
        }))
    }
}

/// A table or view the user may read.
#[derive(Debug, Clone)]
struct Object {
    schema: String,
    name: String,
    view: bool,
}

/// An object's `Name` in Spark's flat list: `schema.table`, the bare table name in the `default`
/// database, as Desktop's Navigator shows them (docs/formats/desktop-connectors.md).
fn flat_name(o: &Object) -> String {
    if o.schema == "default" {
        o.name.clone()
    } else {
        format!("{}.{}", o.schema, o.name)
    }
}

/// The navigation tree and queries of one connector call.
struct HiveSource {
    flavor: Flavor,
    server: Server,
    server_text: String,
    http: bool,
    hierarchical: bool,
    /// The database of a Hive LLAP call: navigation lists its tables and views.
    database: Option<String>,
    query: Option<String>,
    settings: Settings,
    credentials: CredentialProvider,
    tls: Option<Arc<ClientConfig>>,
    conn: Option<Conn>,
    /// The tables of each schema listed (`%`: every table, the flat list).
    listing: HashMap<String, Vec<Object>>,
    schemas: Option<Vec<String>>,
    /// Columns of a table by its quoted name.
    tables: HashMap<String, Vec<RemoteColumn>>,
    /// What the server said to the other sources of the question ([`HiveSource::shared`]).
    told: Option<Asks>,
}

/// Most navigation entries listed.
const MAX_LISTING: usize = 100_000;

/// The configuration of a Spark or Hive session: columns named without their table (Hive's
/// `hive.resultset.use.unique.column.names` is on by default).
const SPARK_CONFIGURATION: &[(&str, &str)] =
    &[("set:hiveconf:hive.resultset.use.unique.column.names", "false")];

impl HiveSource {
    /// The answer of the server to `what`: the one another source of the same question had for the same call and account,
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
        let Ok(c) = (self.credentials)(&self.server_text) else {
            return ask(self);
        };
        told.ask(&c.as_ref().map(|c| (&c.user, c.password.text())), what, || {
            ask(self)
        })
    }

    fn product(&self) -> &'static str {
        self.flavor.product()
    }

    fn connect(&mut self) -> Result<&mut Conn, ConnectError> {
        if self.conn.is_none() {
            let credential = (self.credentials)(&self.server_text)
                .map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?;
            let transport = match (self.http, &credential) {
                (true, _) => Transport::Http,
                (false, Some(_)) => Transport::Sasl,
                (false, None) if self.flavor == Flavor::Impala => Transport::NoSasl,
                (false, None) => {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Credentials,
                        format!("{}: a user name and password are needed", self.product()),
                    ));
                }
            };
            let mut configuration: Vec<(&str, &str)> = match self.flavor {
                Flavor::Impala => Vec::new(),
                _ => SPARK_CONFIGURATION.to_vec(),
            };
            // Hive LLAP: the session starts in the call's database (HiveServer2's `use:database`
            // key), so a native query's unqualified names read from it
            if let Some(db) = &self.database {
                configuration.push(("use:database", db));
            }
            let http_tls = (self.http && self.settings.encrypt).then(|| HttpTls {
                trust_any: self.settings.trust_server_certificate,
                roots: self.settings.extra_roots.clone(),
            });
            let target = conn::Target {
                product: self.product(),
                transport,
                host: &self.server.host,
                port: self.server.port,
                path: &self.server.path,
                user: credential.as_ref().map(|c| c.user.as_str()),
                password: credential.as_ref().map(|c| c.password.text()),
                tls: self.tls.clone(),
                http_tls,
                configuration: &configuration,
                connect_timeout: self.settings.connect_timeout,
                command_timeout: self.settings.command_timeout,
                max_reply: self.settings.max_reply_bytes,
                batch: self.settings.batch_size,
                lingers: self.flavor == Flavor::Impala,
            };
            self.conn = Some(conn::open(&target)?);
        }
        let p = self.product();
        self.conn
            .as_mut()
            .ok_or_else(|| ConnectError::new(ConnectErrorKind::Network, format!("{p}: no connection")))
    }

    /// Runs `f` on the connection; a failure drops it (it may stop in the middle of an answer).
    fn with_conn<T>(
        &mut self,
        f: impl FnOnce(&mut Conn) -> Result<T, ConnectError>,
    ) -> Result<T, ConnectError> {
        let r = f(self.connect()?);
        if r.is_err() {
            self.conn = None;
        }
        r
    }

    fn schemas(&mut self) -> Result<Vec<String>, ConnectError> {
        if let Some(s) = &self.schemas {
            return Ok(s.clone());
        }
        let s = self.shared("schemas", |s| s.with_conn(|c| c.schemas(MAX_LISTING)))?;
        self.schemas = Some(s.clone());
        Ok(s)
    }

    /// The tables of `schema` (`None`: every table). The schema goes to `GetTables` as written:
    /// a `%` or `_` in it matches more, and the answer keeps only the schema's own tables.
    fn objects(&mut self, schema: Option<&str>) -> Result<Vec<Object>, ConnectError> {
        let key = schema.unwrap_or("%").to_string();
        if let Some(l) = self.listing.get(&key) {
            return Ok(l.clone());
        }
        let list: Vec<Object> = self
            .shared(&format!("tables in {key}"), |s| {
                s.with_conn(|c| c.tables(&key, MAX_LISTING))
            })?
            .into_iter()
            .filter(|(s, _, _)| schema.is_none_or(|want| want == s))
            .map(|(schema, name, view)| Object { schema, name, view })
            .collect();
        self.listing.insert(key, list.clone());
        Ok(list)
    }

    /// The quoted name of the table at `path`.
    fn table(&mut self, path: &[String]) -> Result<String, ConnectError> {
        let product = self.product();
        let missing = |what: &str| {
            ConnectError::new(
                ConnectErrorKind::DataSource,
                format!("{product}: no table or view `{what}`"),
            )
        };
        let o = match (&self.database, self.hierarchical, path) {
            (Some(db), _, [name]) => {
                let db = db.clone();
                self.objects(Some(&db))?
                    .into_iter()
                    .find(|o| o.name == *name)
                    .ok_or_else(|| missing(&format!("{db}.{name}")))?
            }
            (Some(_), _, _) => {
                return Err(unsupported(format!(
                    "this {product} navigation path is not a table"
                )));
            }
            (None, true, [db, name]) => self
                .objects(Some(db))?
                .into_iter()
                .find(|o| o.name == *name)
                .ok_or_else(|| missing(&format!("{db}.{name}")))?,
            (None, false, [name]) => self
                .objects(None)?
                .into_iter()
                .find(|o| flat_name(o) == *name)
                .ok_or_else(|| missing(name))?,
            _ => {
                return Err(unsupported(format!(
                    "this {product} navigation path is not a table"
                )));
            }
        };
        Ok(sql::path(&[&o.schema, &o.name]))
    }

    fn table_columns(&mut self, name: &str) -> Result<Vec<RemoteColumn>, ConnectError> {
        if let Some(c) = self.tables.get(name) {
            return Ok(c.clone());
        }
        let cols = self.shared(&format!("columns of {name}"), |s| s.ask_columns(name))?;
        self.tables.insert(name.to_string(), cols.clone());
        Ok(cols)
    }

    /// [`Self::table_columns`], asked of the server.
    fn ask_columns(&mut self, name: &str) -> Result<Vec<RemoteColumn>, ConnectError> {
        let text = sql::columns(name);
        let (mut cols, _) = self.with_conn(|c| c.query(&text, &[], 0))?;
        let compared = |c: &RemoteColumn| c.ty == RemoteType::Text && c.comparable;
        if self.flavor == Flavor::Spark && cols.iter().any(compared) {
            // (an older server, or one that only looks like Spark, does not say: its texts are compared here)
            let said = match self.with_conn(|c| c.query(&sql::types(name), &[], MAX_LISTING)) {
                Ok((_, rows)) => rows,
                Err(e) if e.kind == ConnectErrorKind::DataSource => Vec::new(),
                Err(e) => return Err(e),
            };
            let plain = sql::plain_texts(&said);
            for c in cols.iter_mut().filter(|c| compared(c)) {
                c.comparable = plain.contains(&c.name.as_str());
            }
        }
        Ok(cols)
    }

    /// The statement that reads `q`'s rows: the native query, or the folded one.
    fn statement(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        if q.table.is_empty() {
            let p = self.product();
            return self
                .query
                .clone()
                .ok_or_else(|| unsupported(format!("a {p} navigation table has no rows")));
        }
        self.select(q)
    }

    /// The statement of a folded query, with the tables it joins.
    fn select(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        let name = self.table(&q.table)?;
        let cols = self.table_columns(&name)?;
        let mut joined = Vec::with_capacity(q.joins.len());
        for j in &q.joins {
            let n = self.table(&j.table)?;
            let c = self.table_columns(&n)?;
            joined.push((n, c));
        }
        sql::select(self.flavor, q, &name, &cols, &joined)
            .map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))
    }
}

impl Source for HiveSource {
    /// Impala's databases are listed as `Schema`, as Desktop's Navigator shows them; a query
    /// BIcraft wrote before that (`{[Name = "shop", Kind = "Database"]}`) still finds its database.
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        if self.flavor != Flavor::Impala
            || !self.hierarchical
            || self.database.is_some()
            || !path.is_empty()
            || kind != Some("Database")
            || !self.schemas()?.iter().any(|s| s == name)
        {
            return Ok(None);
        }
        Ok(Some(NavEntry {
            name: name.to_string(),
            kind: "Database".into(),
            leaf: false,
            fields: Vec::new(),
        }))
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        let entry = |o: &Object, name: String, fields: Vec<(String, String)>| NavEntry {
            name,
            kind: if o.view { "View" } else { "Table" }.to_string(),
            leaf: true,
            fields,
        };
        if let Some(db) = self.database.clone() {
            return match path {
                [] => Ok(self
                    .objects(Some(&db))?
                    .iter()
                    .map(|o| entry(o, o.name.clone(), Vec::new()))
                    .collect()),
                _ => Err(unsupported(format!(
                    "this {} navigation path has no children",
                    self.product()
                ))),
            };
        }
        match (self.hierarchical, path) {
            (true, []) => Ok(self
                .schemas()?
                .into_iter()
                .map(|s| NavEntry {
                    name: s,
                    // Desktop's Impala and hierarchical Spark Navigators call a database a
                    // Schema (docs/formats/desktop-connectors.md)
                    kind: if matches!(self.flavor, Flavor::Impala | Flavor::Spark) {
                        "Schema"
                    } else {
                        "Database"
                    }
                    .into(),
                    leaf: false,
                    fields: Vec::new(),
                })
                .collect()),
            (true, [db]) => Ok(self
                .objects(Some(db))?
                .iter()
                .map(|o| entry(o, o.name.clone(), Vec::new()))
                .collect()),
            (false, []) => Ok(self
                .objects(None)?
                .iter()
                .map(|o| {
                    entry(
                        o,
                        flat_name(o),
                        vec![
                            ("Schema".into(), o.schema.clone()),
                            ("Item".into(), o.name.clone()),
                        ],
                    )
                })
                .collect()),
            _ => Err(unsupported(format!(
                "this {} navigation path has no children",
                self.product()
            ))),
        }
    }

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        if path.is_empty() && !self.hierarchical && self.database.is_none() {
            &["Schema", "Item"]
        } else {
            &[]
        }
    }

    fn may_hold_binary(&self) -> bool {
        true
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let name = self.table(path)?;
        self.table_columns(&name)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let text = self.statement(q)?;
        self.with_conn(|c| c.query(&text, &sql::given(q), max_rows))
            .map(|(columns, rows)| RemoteRows { columns, rows })
    }

    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let text = self.statement(q)?;
        let mut chunks = Chunks::new(chunk);
        let r = self
            .connect()?
            .query_each(&text, &sql::given(q), max_rows, &mut |cols, row| {
                chunks.row(cols, row)
            });
        if r.is_err() || chunks.failed() {
            // stopped in the middle of an answer: the connection is not reused
            self.conn = None;
        }
        chunks.finish(r?)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        if q.table.is_empty() {
            return Ok(self.query.clone());
        }
        self.select(q).map(Some)
    }

    fn folds_sort(&self) -> bool {
        true
    }

    /// Not a comparison with a text holding a NUL character, which no constant can write.
    fn folds_filter(&self, pred: &Pred) -> bool {
        !pred.compares(&|v| matches!(v, Literal::Text(t) if t.contains('\0')))
    }

    fn folds_group(&self) -> bool {
        true
    }

    fn folds_having(&self) -> bool {
        true
    }

    fn folds_not(&self) -> bool {
        self.folds_group()
    }

    fn folds_products(&self) -> bool {
        true
    }

    fn folds_join(&self) -> bool {
        true
    }

    /// No `double` key on Impala, which matches no `NaN` with another, nor `-0.0` with `0.0` (4.5.3, observed on
    /// 2027-01-01), as the evaluator does.
    fn joins_types(&self, a: RemoteType, b: RemoteType) -> bool {
        self.flavor != Flavor::Impala || ![a, b].contains(&RemoteType::Double)
    }

    fn root_is_table(&self) -> bool {
        self.query.is_some()
    }

    /// The connector call's root runs the statement as written. HiveServer2 binds no
    /// parameters and nothing folds into the statement, so parameters and `EnableFolding =
    /// true` are refused.
    fn native_query(
        &mut self,
        path: &[String],
        native: &NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        let function = self.flavor.function();
        if !path.is_empty() || self.query.is_some() {
            return Err(unsupported(format!(
                "Value.NativeQuery: give the server ({function})"
            )));
        }
        if native.query.trim().is_empty() {
            return Err(unsupported("Value.NativeQuery: the query is empty"));
        }
        let no_parameters = match &native.parameters {
            Arg::Null => true,
            Arg::Record(f) => f.is_empty(),
            Arg::List(l) => l.is_empty(),
            _ => false,
        };
        if !no_parameters {
            return Err(unsupported(format!(
                "Value.NativeQuery: the {} connector binds no parameters; write the values in the query",
                self.product()
            )));
        }
        if native.fold {
            return Err(unsupported(format!(
                "Value.NativeQuery: EnableFolding is not supported by the {} connector",
                self.product()
            )));
        }
        Ok(Some(Box::new(HiveSource {
            flavor: self.flavor,
            server: self.server.clone(),
            server_text: self.server_text.clone(),
            http: self.http,
            hierarchical: self.hierarchical,
            database: self.database.clone(),
            query: Some(native.query.clone()),
            settings: self.settings.clone(),
            credentials: Arc::clone(&self.credentials),
            tls: self.tls.clone(),
            conn: None,
            listing: HashMap::new(),
            schemas: None,
            tables: HashMap::new(),
            told: None,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connector(flavor: Flavor) -> HiveConnector {
        HiveConnector::new(flavor, Arc::new(|_| Err("none".into())), Settings::default())
    }

    #[test]
    fn arguments_and_options_are_checked() {
        let t = |s: &str| Arg::Text(s.into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        let spark = connector(Flavor::Spark);
        let open = |args: Vec<Arg>| spark.open(SPARK_FUNCTION, &args).map(|_| ());
        assert!(open(vec![t("h:10000"), Arg::Number(0.0)]).is_ok());
        assert!(open(vec![t("http://h:10001/cliservice"), Arg::Number(2.0)]).is_ok());
        for ok in [
            ("BatchSize", Arg::Number(500.0)),
            ("HierarchicalNavigation", Arg::Logical(true)),
            ("Implementation", t("1.0")),
            ("CommandTimeout", Arg::Duration(60_000)),
            ("ConnectionTimeout", Arg::Duration(5_000)),
        ] {
            assert!(
                open(vec![t("h"), Arg::Number(0.0), rec(vec![ok.clone()])]).is_ok(),
                "{ok:?}"
            );
        }
        assert!(
            open(vec![
                t("h"),
                Arg::Number(2.0),
                rec(vec![("Implementation", t("2.0"))])
            ])
            .is_ok()
        );
        for bad in [
            ("Implementation", t("2.0")),
            ("Implementation", t("3.0")),
            ("BatchSize", Arg::Number(0.5)),
            ("BatchSize", Arg::Number(1e6)),
            ("HierarchicalNavigation", t("yes")),
            ("Query", t("SELECT 1")),
        ] {
            assert!(
                open(vec![t("h"), Arg::Number(0.0), rec(vec![bad.clone()])]).is_err(),
                "{bad:?}"
            );
        }
        assert!(open(vec![t("h")]).is_err());
        assert!(open(vec![t("h"), Arg::Number(1.0)]).is_err());
        assert!(open(vec![t("a b"), Arg::Number(0.0)]).is_err());
        assert!(open(vec![t("h"), Arg::Number(0.0), Arg::Null, Arg::Null]).is_err());
        let impala = connector(Flavor::Impala);
        let open = |args: Vec<Arg>| impala.open(IMPALA_FUNCTION, &args).map(|_| ());
        assert!(open(vec![t("h")]).is_ok());
        assert!(open(vec![t("h"), rec(vec![("Implementation", t("2.0"))])]).is_ok());
        assert!(open(vec![t("h"), rec(vec![("BatchSize", Arg::Number(5.0))])]).is_err());
        assert!(open(vec![t("h"), Arg::Null, Arg::Null]).is_err());
        assert!(spark.handles("ApacheSpark.Tables") && !spark.handles("Impala.Database"));
        assert!(impala.handles("Impala.Database"));
        assert_eq!(format!("{:?}", Password::new("secret")), "Password(***)");
    }

    #[test]
    fn hive_llap_arguments_are_checked() {
        let t = |s: &str| Arg::Text(s.into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        let llap = connector(Flavor::HiveLlap);
        let open = |args: Vec<Arg>| llap.open(HIVE_LLAP_FUNCTION, &args).map(|_| ());
        assert!(open(vec![t("h"), t("db"), Arg::Number(1.0)]).is_ok());
        assert!(open(vec![t("http://h:10501"), t("db"), Arg::Number(2.0)]).is_ok());
        assert!(
            open(vec![
                t("h"),
                t("db"),
                Arg::Number(1.0),
                rec(vec![("CommandTimeout", Arg::Duration(60_000))])
            ])
            .is_ok()
        );
        for bad in [
            vec![t("h"), t("db")],
            vec![t("h"), t(" "), Arg::Number(1.0)],
            vec![t("h"), Arg::Number(1.0), Arg::Number(1.0)],
            vec![t("h"), t("db"), Arg::Number(0.0)],
            vec![
                t("h"),
                t("db"),
                Arg::Number(1.0),
                rec(vec![("Implementation", t("2.0"))]),
            ],
            vec![
                t("h"),
                t("db"),
                Arg::Number(1.0),
                rec(vec![("BatchSize", Arg::Number(5.0))]),
            ],
            vec![t("h"), t("db"), Arg::Number(1.0), Arg::Null, Arg::Null],
        ] {
            assert!(open(bad.clone()).is_err(), "{bad:?}");
        }
        let azure = connector(Flavor::AzureHiveLlap);
        let open = |args: Vec<Arg>| azure.open(AZURE_HIVE_LLAP_FUNCTION, &args).map(|_| ());
        assert!(open(vec![t("c.azurehdinsight.net"), t("db")]).is_ok());
        assert!(
            open(vec![
                t("c"),
                t("db"),
                rec(vec![("ConnectionTimeout", Arg::Duration(5_000))])
            ])
            .is_ok()
        );
        assert!(open(vec![t("c"), t("db"), Arg::Null, Arg::Null]).is_err());
        assert!(open(vec![t("c")]).is_err());
        assert!(azure.handles(AZURE_HIVE_LLAP_FUNCTION) && !azure.handles(HIVE_LLAP_FUNCTION));
        assert_eq!(env_prefix("Hive LLAP"), "BICRAFT_HIVELLAP");
    }

    #[test]
    fn native_queries_run_at_the_root_without_parameters() {
        let c = connector(Flavor::Impala);
        let mut root = c.open(IMPALA_FUNCTION, &[Arg::Text("h".into())]).unwrap();
        let native = |query: &str, parameters: Arg, fold: bool| NativeQuery {
            query: query.into(),
            parameters,
            fold,
        };
        let q = "SELECT 1";
        let mut t = root
            .native_query(&[], &native(q, Arg::Null, false))
            .unwrap()
            .unwrap();
        assert!(t.root_is_table() && !t.root_folds());
        assert_eq!(t.native(&RemoteQuery::default()).unwrap().as_deref(), Some(q));
        for refused in [
            native(q, Arg::Record(vec![("p".into(), Arg::Number(1.0))]), false),
            native(q, Arg::Null, true),
            native(" ", Arg::Null, false),
        ] {
            assert!(root.native_query(&[], &refused).is_err(), "{refused:?}");
        }
        assert!(
            root.native_query(&["db".into()], &native(q, Arg::Null, false))
                .is_err()
        );
        assert!(t.native_query(&[], &native(q, Arg::Null, false)).is_err());
    }
}
