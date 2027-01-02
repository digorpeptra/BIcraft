//! L3: the PostgreSQL connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["postgresql"]`), it runs the M function Power BI Desktop writes
//! for PostgreSQL, `PostgreSQL.Database(server, database, options)`, over PostgreSQL's
//! frontend/backend protocol 3.0 ([`proto`]) on TCP, encrypted with TLS ([`tls`]) unless the
//! caller turned encryption off, signing in with a user name and password (SCRAM-SHA-256, md5, or
//! the password itself inside TLS; [`auth`]):
//!
//! - navigation: the database's tables, views, materialized views and foreign tables the user
//!   may read (`Name` `schema.item`, `Schema`, `Item`, `Kind` `Table`/`View`);
//! - the folded query of a table ([`bicraft_data::connect::RemoteQuery`]: columns, row filter,
//!   sort, row limit, grouping, left joins) as one `SELECT` ([`sql`]), run as an extended query
//!   with values in binary format; `[Query = "…"]` runs the native query as given (a simple
//!   query, values in text format), and nothing folds into it;
//! - the foreign keys among the navigated tables (`Tables.GetRelationships`), read from
//!   `pg_constraint` ([`sql::FOREIGN_KEYS`]);
//! - PostgreSQL types mapped to M types ([`types`]); server errors become catchable
//!   `DataSource.Error`s ("PostgreSQL: SQLSTATE: …"), a refused sign-in a credentials error.
//!
//! It also runs Amazon Redshift's `AmazonRedshift.Database(server, database, options)` over the
//! same protocol, TLS required: navigation by schema then table (`Name`, as Power Query's
//! connector), Redshift's catalog view, SQL dialect ([`sql::select_redshift`]) and text-format
//! results, port 5439 by default, no foreign keys.
//!
//! Azure HorizonDB's `AzureHorizonDB.Database(server, database, [CommandTimeout])` (Microsoft
//! Learn's Azure HorizonDB Database connector) runs as `PostgreSQL.Database` does, over TLS only
//! and with no native query: HorizonDB is PostgreSQL-compatible and requires TLS 1.2 or later.
//!
//! [`PostgresConnector::vertica`] runs Vertica's `Vertica.Database(server, database, options)`
//! (`allow_connectors: ["vertica"]`) over Vertica's derivative of the protocol: its own startup
//! message, a SHA-512 or MD5 hashed password, its own row descriptions and type ids, simple
//! queries only (values in text format), port 5433 by default. Navigation by schema then table
//! or view (`Name`, `Kind`), Vertica's catalogue ([`sql::VERTICA_OBJECTS`]) and dialect
//! ([`sql::select_vertica`]); no native query, no foreign keys, sorts not folded.
//!
//! [`PostgresConnector::data_virtuality`] runs Data Virtuality's `DataVirtuality.Database(server,
//! database, options)` (`allow_connectors: ["datavirtuality"]`) over PostgreSQL's protocol, which
//! Data Virtuality's server speaks: PostgreSQL's startup with fewer settings, simple queries only
//! (values in text format), port 35433 by default. Navigation by schema then table or view
//! (`Name`, `Kind`) from `information_schema.tables` ([`sql::DATAVIRTUALITY_OBJECTS`]); columns,
//! filters other than text comparisons and row limits fold ([`sql::select_datavirtuality`]); no
//! native query, no foreign keys.
//!
//! [`netezza::NetezzaConnector`] runs IBM Netezza's `Netezza.Database(server, database, options)`
//! (`allow_connectors: ["netezza"]`) over Netezza's own protocol ([`nz_proto`]): its handshake,
//! TLS, an MD5 or SHA-256 hashed password, text rows and binary records; port 5480 by default.
//! Navigation flat or by schema, Netezza's catalogue views and dialect ([`sql::select_netezza`]);
//! columns, filters and row limits fold; no native query.
//!
//! Network access goes only to the server the query names. The credentials come from a
//! [`CredentialProvider`] the caller supplies, asked when the first connection opens; they are
//! never logged, displayed or written. See `docs/formats/data-sources.md`, *PostgreSQL*.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod auth;
mod conn;
pub mod netezza;
mod nz_conn;
pub mod nz_proto;
mod pages;
mod parts;
pub mod proto;
pub mod server;
mod simple;
pub mod sql;
pub mod tls;
pub mod types;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bicraft_data::connect::{
    Arg, Chunks, ColumnChunks, ConnectError, ConnectErrorKind, Connector, ForeignKey, Literal, NativeQuery,
    NavEntry, Pred, RemoteColumn, RemoteQuery, RemoteRows, RemoteType, RemoteValue, RowsFolding, Source,
    TableKeys,
};
use bicraft_data::sql_params::{Lexis, placeholders};
use bicraft_data::sql_text;
use bicraft_data::told::Told;
use rustls::ClientConfig;

use crate::conn::{Conn, ResultSet};
use crate::proto::Param;

/// Idle PostgreSQL connections shared by the connectors of one session (`bicraft_data::pool`):
/// cloning shares them. A connection goes back when its last answer was read to the end
/// outside a transaction, never one of a native query (`[Query = "…"]` may change the
/// session), and answers an empty query before reuse.
#[derive(Clone, Default, Debug)]
pub struct Pool(bicraft_data::pool::Pool<Conn>);

impl Pool {
    /// A pool whose liveness check waits at most `check`
    /// (`bicraft_data::pool::CHECK_TIMEOUT` by default; tests shorten it).
    pub fn with_check_timeout(check: Duration) -> Self {
        Self(bicraft_data::pool::Pool::with_check_timeout(check))
    }

    /// How many connections wait in the pool.
    pub fn idle_count(&self) -> usize {
        self.0.idle_count()
    }
}

impl bicraft_data::pool::Pooled for Conn {
    fn is_idle(&self) -> bool {
        Conn::is_idle(self)
    }

    fn ping(&mut self) -> Result<(), ConnectError> {
        Conn::ping(self)
    }

    fn bound_wait(&mut self, bound: Option<Duration>) -> Result<(), ConnectError> {
        Conn::bound_wait(self, bound)
    }
}

/// The environment variables the engine's default credential provider and [`Settings::from_env`]
/// read.
pub const USER_ENV: &str = "BICRAFT_POSTGRESQL_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_POSTGRESQL_PASSWORD";
pub const CA_FILE_ENV: &str = "BICRAFT_POSTGRESQL_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_POSTGRESQL_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_POSTGRESQL_ENCRYPT";

/// The M function this connector runs.
pub const FUNCTION: &str = "PostgreSQL.Database";
/// The M function of Power Query's Azure Database for PostgreSQL connector (Microsoft Learn,
/// "Azure Database for PostgreSQL"), run the same way over an encrypted connection only.
pub const AZURE_FUNCTION: &str = "AzurePostgreSQL.Database";
/// The M function of Power Query's Amazon Redshift connector (Microsoft Learn, "Amazon
/// Redshift"), run over the same protocol, encrypted only.
pub const REDSHIFT_FUNCTION: &str = "AmazonRedshift.Database";
/// The M function of Power Query's Azure HorizonDB Database connector (Microsoft Learn, "Azure
/// HorizonDB Database"), run the same way over an encrypted connection only.
pub const HORIZONDB_FUNCTION: &str = "AzureHorizonDB.Database";
/// The M function of Power Query's Vertica connector (Microsoft Learn, "Vertica database"),
/// run by [`PostgresConnector::vertica`].
pub const VERTICA_FUNCTION: &str = "Vertica.Database";
/// The variables of a Vertica user and password ([`PostgresConnector::vertica`]'s credentials).
pub const VERTICA_USER_ENV: &str = "BICRAFT_VERTICA_USER";
pub const VERTICA_PASSWORD_ENV: &str = "BICRAFT_VERTICA_PASSWORD";
/// The M function of Power Query's Data Virtuality LDW connector (Microsoft Learn, "Data
/// Virtuality LDW"), run by [`PostgresConnector::data_virtuality`].
pub const DATAVIRTUALITY_FUNCTION: &str = "DataVirtuality.Database";
/// The variables of a Data Virtuality user and password
/// ([`PostgresConnector::data_virtuality`]'s credentials).
pub const DATAVIRTUALITY_USER_ENV: &str = "BICRAFT_DATAVIRTUALITY_USER";
pub const DATAVIRTUALITY_PASSWORD_ENV: &str = "BICRAFT_DATAVIRTUALITY_PASSWORD";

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

/// A PostgreSQL user and its password (empty when the server asks for none).
#[derive(Debug, Clone)]
pub struct Credential {
    pub user: String,
    pub password: Password,
}

/// Where the credentials of a server come from, asked with the server text of the query when a
/// connection opens (`Err`: why there are none, shown to the user).
pub type CredentialProvider = Arc<dyn Fn(&str) -> Result<Credential, String> + Send + Sync>;

/// How the connector connects.
#[derive(Debug, Clone)]
pub struct Settings {
    pub connect_timeout: Duration,
    /// Longest wait for an answer (`CommandTimeout` of the query overrides it).
    pub command_timeout: Duration,
    /// Encrypt the connection with TLS (the default); false connects without TLS.
    pub encrypt: bool,
    /// Accept any server certificate (still encrypted, but not authenticated).
    pub trust_server_certificate: bool,
    /// More trusted CA certificates (DER), beside the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest single value read (bytes).
    pub max_value_bytes: usize,
    /// Largest message read (bytes): a row with all its values.
    pub max_message_bytes: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            command_timeout: Duration::from_secs(10 * 60),
            encrypt: true,
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            max_value_bytes: 256 << 20,
            max_message_bytes: 512 << 20,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_POSTGRESQL_CA_FILE` (a PEM file of CA certificates),
    /// `BICRAFT_POSTGRESQL_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and `BICRAFT_POSTGRESQL_ENCRYPT`
    /// (`0`/`false`: no TLS) applied.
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
            s.extra_roots = tls::pem_certificates(&text).map_err(|e| format!("{CA_FILE_ENV}: {e}"))?;
        }
        Ok(s)
    }
}

/// The PostgreSQL connector ([`Connector`] named `postgresql`), Vertica's (`vertica`) or Data
/// Virtuality's (`datavirtuality`).
pub struct PostgresConnector {
    credentials: CredentialProvider,
    settings: Settings,
    tls: Mutex<Option<Arc<ClientConfig>>>,
    pool: Pool,
    told: Option<Told>,
    /// Runs `Vertica.Database` only (the connector named `vertica`).
    vertica: bool,
    /// Runs `DataVirtuality.Database` only (the connector named `datavirtuality`).
    datavirtuality: bool,
}

impl PostgresConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
            tls: Mutex::new(None),
            pool: Pool::default(),
            told: None,
            vertica: false,
            datavirtuality: false,
        }
    }

    /// The Vertica connector: `Vertica.Database` over Vertica's protocol, with these
    /// credentials (`BICRAFT_VERTICA_USER` / `_PASSWORD` in the engine) and the PostgreSQL
    /// connector's encryption settings.
    pub fn vertica(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            vertica: true,
            ..Self::new(credentials, settings)
        }
    }

    /// The Data Virtuality connector: `DataVirtuality.Database` over PostgreSQL's protocol, with
    /// these credentials (`BICRAFT_DATAVIRTUALITY_USER` / `_PASSWORD` in the engine) and the
    /// PostgreSQL connector's encryption settings.
    pub fn data_virtuality(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            datavirtuality: true,
            ..Self::new(credentials, settings)
        }
    }

    /// The connector keeping its idle connections in `pool` (shared with the session's other
    /// connectors) instead of a pool of its own.
    #[must_use]
    pub fn with_pool(mut self, pool: Pool) -> Self {
        self.pool = pool;
        self
    }

    /// The connector asking for the tables and their columns only when `told` does not say.
    #[must_use]
    pub fn with_told(mut self, told: Option<Told>) -> Self {
        self.told = told;
        self
    }

    fn tls(&self) -> Result<Option<Arc<ClientConfig>>, ConnectError> {
        if !self.settings.encrypt {
            return Ok(None);
        }
        tls::TLS
            .cached_config(
                &self.tls,
                &self.settings.extra_roots,
                self.settings.trust_server_certificate,
            )
            .map(Some)
    }

    /// `Vertica.Database(server, database, optional options)`: the options Microsoft Learn
    /// documents, `ConnectionTimeout` and `CommandTimeout`, and nothing else.
    fn open_vertica(&self, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let f = VERTICA_FUNCTION;
        let text = |i: usize, what: &str| match args.get(i) {
            Some(Arg::Text(t)) => Ok(t.clone()),
            _ => Err(unsupported(format!("{f}: the {what} must be text"))),
        };
        let server_text = text(0, "server")?;
        let server = server::parse_vertica(&server_text).map_err(unsupported)?;
        let database = text(1, "database")?;
        if database.trim().is_empty() || database.len() > 128 || database.contains('\0') {
            return Err(unsupported(format!(
                "{f}: the database name must be 1 to 128 bytes"
            )));
        }
        if args.len() > 3 {
            return Err(unsupported(format!("{f} takes at most 3 arguments")));
        }
        let mut settings = self.settings.clone();
        match args.get(2) {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                for (name, v) in fields {
                    match (name.as_str(), v) {
                        ("ConnectionTimeout" | "CommandTimeout", Arg::Null) => {}
                        ("ConnectionTimeout", v) => {
                            settings.connect_timeout = bicraft_data::wire::duration(f, name, v)?
                        }
                        ("CommandTimeout", v) => {
                            settings.command_timeout = bicraft_data::wire::duration(f, name, v)?
                        }
                        (n, _) => {
                            return Err(unsupported(format!(
                                "{f}: option `{n}` is not supported by bicraft"
                            )));
                        }
                    }
                }
            }
            Some(_) => return Err(unsupported(format!("{f}: the options must be a record"))),
        }
        Ok(Box::new(PgSource {
            server,
            server_text,
            database,
            query: None,
            params: Vec::new(),
            fold: false,
            settings,
            credentials: Arc::clone(&self.credentials),
            tls: self.tls()?,
            conn: None,
            pool: self.pool.clone(),
            key: None,
            told: self.told.clone(),
            listing: None,
            tables: HashMap::new(),
            keys: HashMap::new(),
            redshift: false,
            vertica: true,
            datavirtuality: false,
        }))
    }

    /// `DataVirtuality.Database(server, database, optional options)`: Microsoft Learn describes
    /// none of the options record's fields, so the record must be empty.
    fn open_datavirtuality(&self, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let f = DATAVIRTUALITY_FUNCTION;
        let text = |i: usize, what: &str| match args.get(i) {
            Some(Arg::Text(t)) => Ok(t.clone()),
            _ => Err(unsupported(format!("{f}: the {what} must be text"))),
        };
        let server_text = text(0, "server")?;
        let server = server::parse_datavirtuality(&server_text).map_err(unsupported)?;
        let database = text(1, "database")?;
        if database.trim().is_empty() || database.len() > 128 || database.contains('\0') {
            return Err(unsupported(format!(
                "{f}: the virtual database name must be 1 to 128 bytes"
            )));
        }
        if args.len() > 3 {
            return Err(unsupported(format!("{f} takes at most 3 arguments")));
        }
        match args.get(2) {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                if let Some((n, _)) = fields.first() {
                    return Err(unsupported(format!(
                        "{f}: option `{n}` is not supported by bicraft (Microsoft Learn documents none)"
                    )));
                }
            }
            Some(_) => return Err(unsupported(format!("{f}: the options must be a record"))),
        }
        Ok(Box::new(PgSource {
            server,
            server_text,
            database,
            query: None,
            params: Vec::new(),
            fold: false,
            settings: self.settings.clone(),
            credentials: Arc::clone(&self.credentials),
            tls: self.tls()?,
            conn: None,
            pool: self.pool.clone(),
            key: None,
            told: self.told.clone(),
            listing: None,
            tables: HashMap::new(),
            keys: HashMap::new(),
            redshift: false,
            vertica: false,
            datavirtuality: true,
        }))
    }
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// Options of `PostgreSQL.Database` that change nothing in the rows bicraft reads (navigation
/// columns of relationships).
const IGNORED_OPTIONS: &[&str] = &["CreateNavigationProperties", "NavigationPropertyNameGenerator"];

impl Connector for PostgresConnector {
    fn name(&self) -> &'static str {
        if self.vertica {
            "vertica"
        } else if self.datavirtuality {
            "datavirtuality"
        } else {
            "postgresql"
        }
    }

    fn handles(&self, function: &str) -> bool {
        if self.vertica {
            return function == VERTICA_FUNCTION;
        }
        if self.datavirtuality {
            return function == DATAVIRTUALITY_FUNCTION;
        }
        function == FUNCTION
            || function == AZURE_FUNCTION
            || function == REDSHIFT_FUNCTION
            || function == HORIZONDB_FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if self.vertica {
            return self.open_vertica(args);
        }
        if self.datavirtuality {
            return self.open_datavirtuality(args);
        }
        let text = |i: usize, what: &str| match args.get(i) {
            Some(Arg::Text(t)) => Ok(t.clone()),
            _ => Err(unsupported(format!("{function}: the {what} must be text"))),
        };
        let server_text = text(0, "server")?;
        let redshift = function == REDSHIFT_FUNCTION;
        let server = if redshift {
            server::parse_redshift(&server_text)
        } else {
            server::parse(&server_text)
        }
        .map_err(unsupported)?;
        if !self.settings.encrypt && (redshift || server::is_redshift(&server.host)) {
            return Err(ConnectError::new(
                ConnectErrorKind::Network,
                format!(
                    "PostgreSQL: `{}` is an Amazon Redshift server, which bicraft reaches over encrypted \
                     connections only; it does not connect to it without TLS (unset {ENCRYPT_ENV}=0)",
                    server.host
                ),
            ));
        }
        // Azure HorizonDB requires TLS on every connection (Microsoft Learn, "TLS in Azure
        // HorizonDB")
        let horizondb = function == HORIZONDB_FUNCTION;
        if !self.settings.encrypt && (horizondb || server::is_horizondb(&server.host)) {
            return Err(ConnectError::new(
                ConnectErrorKind::Network,
                format!(
                    "PostgreSQL: `{}` is an Azure HorizonDB server, which takes encrypted \
                     connections only; bicraft does not connect to it without TLS (unset \
                     {ENCRYPT_ENV}=0)",
                    server.host
                ),
            ));
        }
        // Azure Database for PostgreSQL takes encrypted connections only: nothing, not even a
        // password hash, goes to it over plain TCP
        if !self.settings.encrypt && (function == AZURE_FUNCTION || server::is_azure(&server.host)) {
            return Err(ConnectError::new(
                ConnectErrorKind::Network,
                format!(
                    "PostgreSQL: `{}` is an Azure Database for PostgreSQL server, which takes encrypted \
                     connections only; bicraft does not connect to it without TLS (unset \
                     {ENCRYPT_ENV}=0)",
                    server.host
                ),
            ));
        }
        let database = text(1, "database")?;
        if database.trim().is_empty() || database.len() > 63 || database.contains('\0') {
            return Err(unsupported(format!(
                "{function}: the database name must be 1 to 63 bytes"
            )));
        }
        if args.len() > 3 {
            return Err(unsupported(format!("{function} takes at most 3 arguments")));
        }
        let mut settings = self.settings.clone();
        let mut query = None;
        match args.get(2) {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                for (name, v) in fields {
                    match (name.as_str(), v) {
                        // Redshift's options (Learn): the driver version and the rows fetched per
                        // round trip change nothing in the rows read; a Microsoft Entra sign-in
                        // (ProviderName) is not supported
                        ("Implementation", Arg::Null) if redshift => {}
                        ("Implementation", Arg::Text(t)) if redshift && t == "2.0" => {}
                        ("BatchSize", Arg::Null | Arg::Number(_)) if redshift => {}
                        (n, _) if redshift => {
                            return Err(unsupported(format!(
                                "{function}: option `{n}` is not supported by bicraft"
                            )));
                        }
                        // Azure HorizonDB's only option (Learn) is the command timeout: no native
                        // query, no relationship columns
                        ("CommandTimeout", v) if horizondb => {
                            settings.command_timeout = bicraft_data::wire::duration(function, name, v)?
                        }
                        (n, _) if horizondb => {
                            return Err(unsupported(format!(
                                "{function}: option `{n}` is not supported (Azure HorizonDB \
                                 Database takes CommandTimeout only)"
                            )));
                        }
                        ("Query", Arg::Text(q)) => query = Some(q.clone()),
                        ("Query", Arg::Null) => {}
                        ("CommandTimeout", v) => {
                            settings.command_timeout = bicraft_data::wire::duration(FUNCTION, name, v)?
                        }
                        (n, _) if IGNORED_OPTIONS.contains(&n) => {}
                        (n, _) => {
                            return Err(unsupported(format!(
                                "{function}: option `{n}` is not supported by bicraft"
                            )));
                        }
                    }
                }
            }
            Some(_) => return Err(unsupported(format!("{function}: the options must be a record"))),
        }
        if query.as_ref().is_some_and(|q| q.trim().is_empty()) {
            return Err(unsupported(format!("{function}: the Query option is empty")));
        }
        Ok(Box::new(PgSource {
            server,
            server_text,
            database,
            query,
            params: Vec::new(),
            fold: false,
            settings,
            credentials: Arc::clone(&self.credentials),
            tls: self.tls()?,
            conn: None,
            pool: self.pool.clone(),
            key: None,
            told: self.told.clone(),
            listing: None,
            tables: HashMap::new(),
            keys: HashMap::new(),
            redshift,
            vertica: false,
            datavirtuality: false,
        }))
    }
}

/// A table or view the user may read.
#[derive(Debug, Clone)]
struct Object {
    schema: String,
    item: String,
    view: bool,
    /// The numbers of its columns whose collation finds unlike texts equal ([`sql::OBJECTS`]).
    loose: Vec<i16>,
    /// The pages the catalogue last counted, of a table several connections may read ([`pages`]):
    /// under zero when it never did.
    pages: Option<i64>,
    /// The catalogue says so of the tables that have pages.
    sized: bool,
}

/// The navigation tree and queries of one connector call.
struct PgSource {
    server: server::Server,
    server_text: String,
    database: String,
    query: Option<String>,
    /// The parameters bound to `query`'s `$1`, `$2`… (`Value.NativeQuery`); with some, the query
    /// and every statement over it run as extended queries.
    params: Vec<Param>,
    /// `Value.NativeQuery` with `EnableFolding = true`: later steps fold over the query.
    fold: bool,
    settings: Settings,
    credentials: CredentialProvider,
    tls: Option<Arc<ClientConfig>>,
    conn: Option<Conn>,
    /// Where `conn` goes when the source is dropped.
    pool: Pool,
    /// `conn`'s key in `pool`; `None`: it does not go back (a native query's).
    key: Option<u64>,
    /// What the server said to the other sources of the question ([`PgSource::shared`]).
    told: Option<Told>,
    listing: Option<Vec<Object>>,
    /// Columns of a table by its quoted name.
    tables: HashMap<String, Vec<RemoteColumn>>,
    /// What the catalog says of a table, by its navigation name.
    keys: HashMap<String, TableKeys>,
    /// `AmazonRedshift.Database`: schema then table navigation, Redshift's catalog and dialect.
    redshift: bool,
    /// `Vertica.Database`: schema then table navigation, Vertica's protocol, catalog and
    /// dialect, simple queries only.
    vertica: bool,
    /// `DataVirtuality.Database`: schema then table navigation, PostgreSQL's protocol with simple
    /// queries only, `information_schema` and Data Virtuality's SQL.
    datavirtuality: bool,
}

/// Most navigation entries listed.
const MAX_LISTING: usize = 100_000;

fn text_at(row: &[RemoteValue], i: usize) -> Option<String> {
    match row.get(i) {
        Some(RemoteValue::Text(t)) => Some(t.clone()),
        _ => None,
    }
}

/// Statements read by several connections as parts of a table's pages ([`parts`]).
static PARTED: AtomicUsize = AtomicUsize::new(0);

/// Tests: how many statements were read by several connections, but for tables read whole.
#[cfg(feature = "fake-server")]
pub fn reads_by_parts() -> usize {
    PARTED.load(Ordering::Relaxed)
}

impl PgSource {
    fn connect(&mut self) -> Result<&mut Conn, ConnectError> {
        if self.conn.is_none() {
            let (conn, key) = self.connection()?;
            self.conn = Some(conn);
            self.key = key;
        }
        self.conn
            .as_mut()
            .ok_or_else(|| ConnectError::new(ConnectErrorKind::Network, "PostgreSQL: no connection"))
    }

    /// What this source's connections are opened with and what stays with them, signed in with `credential`.
    fn signed_in(&self, credential: &Credential) -> impl Hash {
        let s = &self.settings;
        (
            (
                &self.server.host,
                self.server.port,
                &self.database,
                &credential.user,
                credential.password.text(),
            ),
            (self.tls.is_some(), s.trust_server_certificate, &s.extra_roots),
            (s.command_timeout, s.max_message_bytes, s.max_value_bytes),
            (self.redshift, self.vertica, self.datavirtuality),
        )
    }

    /// The answer of the server to `what`: the one another source of the same question had under the same sign-in and
    /// the same native query, else that of `ask`.
    fn shared<T: Clone + Send + Sync + 'static>(
        &mut self,
        what: &str,
        ask: impl FnOnce(&mut Self) -> Result<T, ConnectError>,
    ) -> Result<T, ConnectError> {
        let Some(told) = self.told.clone() else {
            return ask(self);
        };
        // (without credentials, `ask` says so)
        let Ok(credential) = (self.credentials)(&self.server_text) else {
            return ask(self);
        };
        let key = told.key(&(
            "postgresql",
            self.signed_in(&credential),
            (&self.query, &self.params),
        ));
        told.ask(key, what, || ask(self))
    }

    /// A connection of the pool or a new one, and its key there.
    fn connection(&self) -> Result<(Conn, Option<u64>), ConnectError> {
        let credential = (self.credentials)(&self.server_text)
            .map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?;
        let target = conn::Target {
            host: &self.server.host,
            port: self.server.port,
            user: &credential.user,
            password: credential.password.text(),
            database: &self.database,
            tls: self.tls.clone(),
            connect_timeout: self.settings.connect_timeout,
            command_timeout: self.settings.command_timeout,
            max_message: self.settings.max_message_bytes,
            max_value: self.settings.max_value_bytes,
            redshift: self.redshift,
            vertica: self.vertica,
            datavirtuality: self.datavirtuality,
        };
        // a native query may change the session: its connection is its own
        let key = self
            .query
            .is_none()
            .then(|| self.pool.0.key(&self.signed_in(&credential)));
        let reused = key.and_then(|k| self.pool.0.take(k));
        let conn = match reused {
            Some(c) => c,
            None => conn::open(&target)?,
        };
        Ok((conn, key))
    }

    /// The quoted name of the table `q` reads whole, but for its columns, when it is worth several connections.
    fn many_pages(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let whole = RemoteQuery {
            table: q.table.clone(),
            columns: q.columns.clone(),
            wide_sums: q.wide_sums,
            ..RemoteQuery::default()
        };
        let [path] = q.table.as_slice() else {
            return Ok(None);
        };
        if *q != whole || self.query.is_some() || self.by_schema() || pages::connections(u64::MAX) < 2 {
            return Ok(None);
        }
        let listed = self.objects()?;
        let object = listed
            .iter()
            .find(|o| format!("{}.{}", o.schema, o.item) == *path);
        let many = |o: &&Object| {
            o.pages
                .is_some_and(|n| u64::try_from(n).is_ok_and(|n| n >= pages::MANY) || n < 0)
        };
        Ok(object.filter(many).map(|o| sql::path(&[&o.schema, &o.item])))
    }

    /// Whether the rows of `q` may be worth several connections: not those of a table the catalogue says to be small, nor of
    /// a server whose catalogue does not say.
    fn may_have_parts(&self, q: &RemoteQuery) -> bool {
        let [path] = q.table.as_slice() else {
            return self.query.is_some();
        };
        let listed = self.listing.iter().flatten();
        let mut own = listed.filter(|o| format!("{}.{}", o.schema, o.item) == *path);
        let small = |n: i64| u64::try_from(n).is_ok_and(|n| n < pages::MANY);
        own.any(|o| o.sized && !o.pages.is_some_and(small))
    }

    /// Reads `table`, all its rows by several connections ([`pages`]); `false` when nothing was read, so one is to.
    fn fetch_pages(
        &mut self,
        q: &RemoteQuery,
        table: &str,
        max_rows: usize,
        out: &mut ColumnChunks<'_>,
    ) -> Result<bool, ConnectError> {
        let text = self.select(q)?;
        let (mut first, key) = match self.conn.take() {
            Some(c) => (c, self.key),
            None => self.connection()?,
        };
        let first_range = pages::range_of(&text, 0, true);
        let begun =
            pages::share(&mut first, table).and_then(|shared| Ok((first.columns_of(&first_range)?, shared)));
        let ready = match begun {
            Ok((described, shared)) if pages::connections(shared.pages) > 1 => Some((described, shared)),
            _ => None,
        };
        let Some(((fields, columns), shared)) = ready else {
            // whatever the server refused, it is asked for the rows as if nothing had been tried
            if pages::end(&mut first).is_ok() {
                (self.conn, self.key) = (Some(first), key);
            }
            return Ok(false);
        };
        let count = pages::ranges(shared.pages);
        let range = |at: u64| pages::range_of(&text, at, at.saturating_add(1) == count);
        self.read_ranges(
            (first, key),
            &shared,
            (&fields, columns),
            (&range, count),
            max_rows,
            out,
        )?;
        Ok(true)
    }

    /// Reads the rows of the statement `text` by several connections when they are those of one table's pages
    /// ([`parts`]); `false` when nothing was read, so one is to.
    fn fetch_parts(
        &mut self,
        text: &str,
        max_rows: usize,
        out: &mut ColumnChunks<'_>,
    ) -> Result<bool, ConnectError> {
        if self.by_schema() || !self.params.is_empty() || pages::connections(u64::MAX) < 2 {
            return Ok(false);
        }
        let Some(statement) = simple::Simple::of(text) else {
            return Ok(false);
        };
        let (mut first, key) = match self.conn.take() {
            Some(c) => (c, self.key),
            None => self.connection()?,
        };
        let begun = pages::share_snapshot(&mut first).and_then(|snapshot| {
            let parts = parts::of(&mut first, statement)?;
            // (described as the statement itself: that is what the rows are)
            let described = first.columns_of(text)?;
            let of_range = first.columns_of(&parts.range(0))?;
            let same = described
                .0
                .iter()
                .map(|f| (&f.name, f.type_oid))
                .eq(of_range.0.iter().map(|f| (&f.name, f.type_oid)));
            let pages = parts.pages;
            same.then_some((parts, described, pages::Shared { snapshot, pages }))
                .ok_or_else(|| ConnectError::new(ConnectErrorKind::DataSource, "other columns"))
        });
        let (parts, (fields, columns), shared) = match begun {
            Ok(b) => b,
            Err(e) => {
                // whatever the server refused, it is asked for the rows as if nothing had been tried
                if e.kind != ConnectErrorKind::Network && pages::end(&mut first).is_ok() {
                    (self.conn, self.key) = (Some(first), key);
                }
                return Ok(false);
            }
        };
        PARTED.fetch_add(1, Ordering::Relaxed);
        let range = |at: u64| parts.range(at);
        self.read_ranges(
            (first, key),
            &shared,
            (&fields, columns),
            (&range, parts.ranges),
            max_rows,
            out,
        )?;
        Ok(true)
    }

    /// Reads the rows of the statements of each range on `first` and the connections the server gives beside it, each back
    /// in the pool once its transaction is over.
    fn read_ranges(
        &mut self,
        (first, key): (Conn, Option<u64>),
        shared: &pages::Shared,
        (fields, columns): (&[proto::Field], Vec<RemoteColumn>),
        (range, ranges): (&(dyn Fn(u64) -> String + Sync), u64),
        max_rows: usize,
        out: &mut ColumnChunks<'_>,
    ) -> Result<(), ConnectError> {
        let leave = pages::Leave::of(pages::connections(shared.pages).saturating_sub(1));
        let mut conns = vec![first];
        conns.extend(self.others(leave.count, shared));
        out.begin(&columns)?;
        pages::read(&mut conns, range, ranges, fields, max_rows, out)?;
        for (i, mut c) in conns.into_iter().enumerate() {
            if pages::end(&mut c).is_ok() {
                if i == 0 {
                    (self.conn, self.key) = (Some(c), key);
                } else {
                    self.pool.0.give_back(key, Some(c));
                }
            }
        }
        out.finish(columns)
    }

    /// At most `count` other connections in the shared transaction, opened at once: those the server gives.
    fn others(&self, count: usize, shared: &pages::Shared) -> Vec<Conn> {
        let ends = bicraft_env::deadline::here();
        let open = || {
            let _ends = bicraft_env::deadline::enter(ends.clone());
            let (mut c, _) = self.connection().ok()?;
            pages::join(&mut c, shared).ok()?;
            Some(c)
        };
        std::thread::scope(|scope| {
            let all: Vec<_> = (0..count)
                .filter_map(|_| std::thread::Builder::new().spawn_scoped(scope, open).ok())
                .collect();
            all.into_iter().filter_map(|t| t.join().ok().flatten()).collect()
        })
    }

    /// Runs `f` on the connection; a failure other than a server error drops it.
    fn with<T>(&mut self, f: impl FnOnce(&mut Conn) -> Result<T, ConnectError>) -> Result<T, ConnectError> {
        let r = f(self.connect()?);
        if let Err(e) = &r
            && e.kind != ConnectErrorKind::DataSource
        {
            self.conn = None;
        }
        r
    }

    /// The server in errors: Vertica, Data Virtuality, else PostgreSQL (Amazon Redshift's too).
    fn product(&self) -> &'static str {
        if self.vertica {
            "Vertica"
        } else if self.datavirtuality {
            proto::DATA_VIRTUALITY
        } else {
            "PostgreSQL"
        }
    }

    /// Whether the navigation goes by schema, then table: Amazon Redshift's, Vertica's and Data
    /// Virtuality's.
    fn by_schema(&self) -> bool {
        self.redshift || self.vertica || self.datavirtuality
    }

    fn objects(&mut self) -> Result<Vec<Object>, ConnectError> {
        if let Some(l) = &self.listing {
            return Ok(l.clone());
        }
        let list = self.shared("tables", Self::list_objects)?;
        self.listing = Some(list.clone());
        Ok(list)
    }

    fn list_objects(&mut self) -> Result<Vec<Object>, ConnectError> {
        let listing = if self.redshift {
            sql::REDSHIFT_OBJECTS
        } else if self.vertica {
            sql::VERTICA_OBJECTS
        } else if self.datavirtuality {
            sql::DATAVIRTUALITY_OBJECTS
        } else {
            sql::OBJECTS
        };
        let r = match self.with(|c| c.simple_query(listing, MAX_LISTING)) {
            Err(e) if listing == sql::OBJECTS && e.kind == ConnectErrorKind::DataSource => {
                self.with(|c| c.simple_query(sql::PLAIN_OBJECTS, MAX_LISTING))?
            }
            r => r?,
        };
        Ok(r.rows
            .iter()
            .filter_map(|row| {
                Some(Object {
                    schema: text_at(row, 0)?,
                    item: text_at(row, 1)?,
                    view: matches!(text_at(row, 2)?.as_str(), "v" | "m" | "VIEW"),
                    loose: text_at(row, 3)
                        .map(|n| n.split(',').filter_map(|n| n.trim().parse().ok()).collect())
                        .unwrap_or_default(),
                    pages: match row.get(4) {
                        Some(RemoteValue::Int(n)) => Some(*n),
                        _ => None,
                    },
                    sized: row.len() > 4,
                })
            })
            .collect())
    }

    /// The quoted name of the table at `path`; a folding native query's root is the query as a
    /// derived table.
    fn table(&mut self, path: &[String]) -> Result<String, ConnectError> {
        if let (true, [], Some(q)) = (self.fold, path, &self.query) {
            return Ok(sql::derived(q));
        }
        // PostgreSQL navigates `schema.item` in one step, Redshift, Vertica and Data Virtuality
        // the schema then the item
        let (schema, item) = match (self.by_schema(), path) {
            (false, [name]) => (None, name.as_str()),
            (true, [schema, item]) => (Some(schema.as_str()), item.as_str()),
            _ => return Err(unsupported("this PostgreSQL navigation path is not a table")),
        };
        let list = self.objects()?;
        let o = list
            .iter()
            .find(|o| match schema {
                Some(schema) => o.schema == schema && o.item == item,
                None => format!("{}.{}", o.schema, o.item) == item,
            })
            .ok_or_else(|| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("{}: no table or view `{}`", self.product(), path.join(".")),
                )
            })?;
        Ok(sql::path(&[&o.schema, &o.item]))
    }

    fn table_columns(&mut self, name: &str) -> Result<Vec<RemoteColumn>, ConnectError> {
        if let Some(c) = self.tables.get(name) {
            return Ok(c.clone());
        }
        let cols = self.shared(&format!("columns of {name}"), |s| s.describe_table(name))?;
        self.tables.insert(name.to_string(), cols.clone());
        Ok(cols)
    }

    fn describe_table(&mut self, name: &str) -> Result<Vec<RemoteColumn>, ConnectError> {
        let text = sql::columns(name);
        let params = self.params.clone();
        // Vertica and Data Virtuality: the statement run as a simple query, any row of it refused
        if self.vertica || self.datavirtuality {
            return Ok(self.with(|c| c.simple_query(&text, 0))?.columns);
        }
        let mut listed = self.listing.iter().flatten();
        let loose = listed
            .find(|o| sql::path(&[&o.schema, &o.item]) == name)
            .map(|o| o.loose.clone())
            .unwrap_or_default();
        let fields = self.with(|c| c.describe(&text, &params))?;
        let columns: Vec<RemoteColumn> = fields
            .iter()
            .map(|f| types::column(&f.name, f.type_oid))
            .collect();
        // a statement of the user's own, which the listing does not know
        let own = match self.query.is_some() && !self.redshift {
            true if columns.iter().any(|c| c.ty == RemoteType::Text) => self.loose_columns()?,
            _ => Vec::new(),
        };
        let is_loose = |f: &proto::Field| {
            loose.contains(&f.column) || own.iter().any(|(t, c)| (*t, *c) == (f.table_oid, f.column))
        };
        let columns = fields.iter().zip(columns);
        Ok(columns
            .map(|(f, c)| if is_loose(f) { types::under_c(c) } else { c })
            .collect())
    }

    /// The columns of the database whose collation finds unlike texts equal ([`sql::LOOSE_COLUMNS`]).
    fn loose_columns(&mut self) -> Result<Vec<(u32, i16)>, ConnectError> {
        let r = match self.with(|c| c.simple_query(sql::LOOSE_COLUMNS, MAX_LISTING)) {
            // a server that speaks PostgreSQL's protocol without all of its catalogue
            Err(e) if e.kind == ConnectErrorKind::DataSource => return Ok(Vec::new()),
            r => r?,
        };
        let read = |row: &Vec<RemoteValue>| {
            let (table, column) = (text_at(row, 0)?, text_at(row, 1)?);
            Some((table.parse().ok()?, column.parse().ok()?))
        };
        Ok(r.rows.iter().filter_map(read).collect())
    }

    /// The statement that reads `q`'s rows and whether it is sent as a simple query, values in
    /// text format (the native query without parameters, and every statement to Vertica and Data
    /// Virtuality).
    fn statement(&mut self, q: &RemoteQuery) -> Result<(String, bool), ConnectError> {
        if q.table.is_empty() && !(self.fold && !NativeQuery::plain(q)) {
            let Some(native) = self.query.clone() else {
                return Err(unsupported("a PostgreSQL navigation table has no rows"));
            };
            return Ok((native, self.params.is_empty()));
        }
        Ok((self.select(q)?, self.vertica || self.datavirtuality))
    }

    /// The statement of a folded query, with the tables it joins.
    fn select(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        self.select_columns(q).map(|(text, _)| text)
    }

    /// The statement of a folded query, and the columns of its rows, which another may read
    /// ([`RemoteQuery::rows`], [`RemoteQuery::join_rows`]).
    fn select_columns(&mut self, q: &RemoteQuery) -> Result<(String, Vec<RemoteColumn>), ConnectError> {
        let failed = |e: String| ConnectError::new(ConnectErrorKind::DataSource, e);
        let (mut name, all) = match &q.rows {
            Some(r) => {
                let (text, columns) = self.select_columns(&r.query)?;
                sql::rows(&text, &columns, r.change.as_ref()).map_err(failed)?
            }
            None => {
                let name = self.table(&q.table)?;
                let all = self.table_columns(&name)?;
                (name, all)
            }
        };
        let cols = q.own_columns(all.clone());
        if !q.union.is_empty() {
            let mut names = Vec::with_capacity(q.union.len());
            for b in &q.union {
                names.push(self.table(&b.table)?);
            }
            name = sql::union(q, &names, &all).map_err(failed)?;
        }
        let mut joined = Vec::with_capacity(q.joins.len());
        for (at, j) in q.joins.iter().enumerate() {
            joined.push(match q.joined_rows(at) {
                Some(r) => {
                    let (text, columns) = self.select_columns(&r.query)?;
                    sql::rows(&text, &columns, r.change.as_ref()).map_err(failed)?
                }
                None => {
                    let n = self.table(&j.table)?;
                    let c = self.table_columns(&n)?;
                    (n, c)
                }
            });
        }
        let select = if self.redshift {
            sql::select_redshift
        } else if self.vertica {
            sql::select_vertica
        } else if self.datavirtuality {
            sql::select_datavirtuality
        } else {
            sql::select
        };
        let text = select(q, &name, &cols, &joined).map_err(failed)?;
        let columns = sql_text::output(q, &cols, &joined).map_err(failed)?;
        Ok((text, columns))
    }
}

impl PgSource {
    /// Amazon Redshift's, Vertica's and Data Virtuality's navigation (Power Query's connectors):
    /// the root lists the schemas (`Kind` `Schema`), a schema its tables and views, each named by
    /// itself.
    fn schema_list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        let list = self.objects()?;
        match path {
            [] => {
                let mut schemas: Vec<&str> = list.iter().map(|o| o.schema.as_str()).collect();
                schemas.sort_unstable();
                schemas.dedup();
                Ok(schemas
                    .into_iter()
                    .map(|s| NavEntry {
                        name: s.to_string(),
                        kind: "Schema".into(),
                        leaf: false,
                        fields: Vec::new(),
                    })
                    .collect())
            }
            [schema] => Ok(list
                .iter()
                .filter(|o| o.schema == *schema)
                .map(|o| NavEntry {
                    name: o.item.clone(),
                    kind: if o.view { "View" } else { "Table" }.to_string(),
                    leaf: true,
                    fields: Vec::new(),
                })
                .collect()),
            _ => Err(unsupported(format!(
                "this {} navigation path has no children",
                if self.redshift {
                    "Amazon Redshift"
                } else {
                    self.product()
                }
            ))),
        }
    }
}

/// Whether `pred` compares a text: with a text constant, or under a collation.
fn compares_text(pred: &Pred) -> bool {
    match pred {
        Pred::Compare { value, .. } => matches!(value, Literal::Text(_)),
        Pred::In { values, .. } => values.iter().any(|v| matches!(v, Literal::Text(_))),
        Pred::IsNull(_) | Pred::NotNull(_) | Pred::Columns { .. } => false,
        Pred::And(v) | Pred::Or(v) => v.iter().any(compares_text),
        Pred::Collated { .. } | Pred::AnyCase { .. } => true,
        Pred::Not(p) => compares_text(p),
        Pred::Among { filter, .. } => filter.iter().any(compares_text),
    }
}

impl Drop for PgSource {
    /// The connection goes back to the pool when it waits for a statement (`bicraft_data::pool`).
    fn drop(&mut self) {
        self.pool.0.give_back(self.key, self.conn.take());
    }
}

fn rows(r: ResultSet) -> RemoteRows {
    RemoteRows {
        columns: r.columns,
        rows: r.rows,
    }
}

impl Source for PgSource {
    fn lookup(
        &mut self,
        _path: &[String],
        _name: &str,
        _kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if self.by_schema() {
            return self.schema_list(path);
        }
        if !path.is_empty() {
            return Err(unsupported("this PostgreSQL navigation path has no children"));
        }
        Ok(self
            .objects()?
            .iter()
            .map(|o| NavEntry {
                name: format!("{}.{}", o.schema, o.item),
                kind: if o.view { "View" } else { "Table" }.to_string(),
                leaf: true,
                fields: vec![
                    ("Schema".into(), o.schema.clone()),
                    ("Item".into(), o.item.clone()),
                ],
            })
            .collect())
    }

    fn may_hold_binary(&self) -> bool {
        true
    }

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        if path.is_empty() && !self.by_schema() {
            &["Schema", "Item"]
        } else {
            &[]
        }
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let name = self.table(path)?;
        self.table_columns(&name)
    }

    /// A `numeric(p, s)` whose `s` is 4 at most (`atttypmod`: `((p << 16) | s) + 4`, -1 without them).
    fn cents(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        if self.vertica || self.datavirtuality {
            return Ok(Vec::new());
        }
        let name = self.table(path)?;
        let text = sql::columns(&name);
        let params = self.params.clone();
        self.shared(&format!("cents of {name}"), |s| {
            let fields = s.with(|c| c.describe(&text, &params))?;
            let cents = |f: &&proto::Field| {
                f.type_oid == types::oid::NUMERIC
                    && f.type_mod
                        .checked_sub(4)
                        .is_some_and(|m| m >= 0 && m & 0x7ff <= 4)
            };
            Ok(fields.iter().filter(cents).map(|f| f.name.clone()).collect())
        })
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let (text, simple) = self.statement(q)?;
        let params = self.params.clone();
        self.with(|c| {
            if simple {
                c.simple_query(&text, max_rows)
            } else {
                c.extended_query(&text, &params, max_rows)
            }
        })
        .map(rows)
    }

    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let (text, simple) = self.statement(q)?;
        let params = self.params.clone();
        let mut chunks = Chunks::new(chunk);
        let read = self.with(|c| {
            let mut sink = |cols: &[RemoteColumn], row| chunks.row(cols, row);
            if simple {
                c.simple_query_each(&text, max_rows, &mut sink)
            } else {
                c.extended_query_each(&text, &params, max_rows, &mut sink)
            }
        });
        if chunks.failed() {
            // stopped in the middle of an answer: the connection is not reused
            self.conn = None;
        }
        chunks.finish(read?)
    }

    /// Each value of a data row decoded from the message into its column (G139).
    fn fetch_columns(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        out: &mut ColumnChunks<'_>,
    ) -> Result<(), ConnectError> {
        if let Some(table) = self.many_pages(q)?
            && self.fetch_pages(q, &table, max_rows, out)?
        {
            return Ok(());
        }
        let (text, simple) = self.statement(q)?;
        if self.may_have_parts(q) && self.fetch_parts(&text, max_rows, out)? {
            return Ok(());
        }
        let params = self.params.clone();
        let read = self.with(|c| {
            if simple {
                c.simple_query_columns(&text, max_rows, out)
            } else {
                c.extended_query_columns(&text, &params, max_rows, out)
            }
        });
        if out.failed() {
            // stopped in the middle of an answer: the connection is not reused
            self.conn = None;
        }
        out.finish(read?)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        if q.table.is_empty() && !(self.fold && !NativeQuery::plain(q)) {
            return Ok(self.query.clone());
        }
        self.select(q).map(Some)
    }

    /// Not on Vertica and Data Virtuality: where their `ORDER BY` puts nulls (and Data
    /// Virtuality's text order) is not settled here (M puts nulls first ascending), so the
    /// evaluator sorts.
    fn folds_sort(&self) -> bool {
        !self.vertica && !self.datavirtuality
    }

    /// Not a text comparison on Data Virtuality, whose collation is not documented, nor one with a
    /// text holding a NUL character, which no value here holds and no literal can write.
    fn folds_filter(&self, pred: &Pred) -> bool {
        !(self.datavirtuality && compares_text(pred))
            && !pred.compares(&|v| matches!(v, Literal::Text(t) if t.contains('\0')))
    }

    /// Not on Data Virtuality: its keys may be text, compared under an undocumented collation.
    fn folds_group(&self) -> bool {
        !self.datavirtuality
    }

    fn folds_not(&self) -> bool {
        self.folds_group()
    }

    fn folds_moments(&self) -> bool {
        self.folds_fractions()
    }

    fn folds_columns(&self) -> bool {
        self.folds_fractions()
    }

    fn folds_fractions(&self) -> bool {
        self.folds_join() && self.folds_upper_key()
    }

    fn named_within(&mut self, path: &[String]) -> Result<Option<String>, ConnectError> {
        if !(self.folds_join() && self.folds_upper_key()) {
            return Ok(None);
        }
        self.table(path).map(Some)
    }

    fn folds_any_case(&self) -> bool {
        self.folds_upper_key()
    }

    fn folds_products(&self) -> bool {
        !self.datavirtuality
    }

    /// PostgreSQL's `COLLATE "C"` (the bytes of the database's encoding) and Vertica's binary
    /// collation; not Redshift, whose `COLLATE(c, 'case_sensitive')` order is not documented, nor
    /// Data Virtuality, whose collation is not.
    fn folds_text_order(&self) -> bool {
        !self.redshift && !self.datavirtuality
    }

    /// PostgreSQL's own dialect, and Redshift's.
    fn folds_having(&self) -> bool {
        !self.vertica && !self.datavirtuality
    }

    /// Not on Data Virtuality: the join's keys may be text.
    fn folds_join(&self) -> bool {
        self.query.is_none() && !self.datavirtuality
    }

    /// PostgreSQL's own dialect only.
    fn folds_rows(&self) -> Option<RowsFolding> {
        self.folds_union().then_some(RowsFolding {
            full_join: true,
            median: true,
            average: true,
            exact_texts: true,
            mixed_decimals: true,
        })
    }

    fn folds_fill(&mut self) -> Result<bool, ConnectError> {
        Ok(true)
    }

    fn table_keys(&mut self, path: &[String]) -> Result<TableKeys, ConnectError> {
        let [name] = path else {
            return Ok(TableKeys::default());
        };
        if let Some(k) = self.keys.get(name) {
            return Ok(k.clone());
        }
        let list = self.objects()?;
        let Some(o) = list.iter().find(|o| format!("{}.{}", o.schema, o.item) == *name) else {
            return Ok(TableKeys::default());
        };
        let text = sql::table_keys(&o.schema, &o.item).map_err(unsupported)?;
        let keys = match self.with(|c| c.simple_query(&text, MAX_LISTING)) {
            Ok(r) => TableKeys::from_rows(&r.rows),
            // a server that speaks PostgreSQL's protocol without all of its catalogue
            Err(e) if e.kind == ConnectErrorKind::DataSource => TableKeys::default(),
            Err(e) => return Err(e),
        };
        self.keys.insert(name.clone(), keys.clone());
        Ok(keys)
    }

    /// PostgreSQL's own dialect only (its `UPPER` under `COLLATE "C"`).
    fn folds_upper_key(&self) -> bool {
        self.query.is_none() && !self.redshift && !self.vertica && !self.datavirtuality
    }

    /// PostgreSQL's own dialect only (its [`sql::union`]).
    fn folds_union(&self) -> bool {
        self.query.is_none() && !self.redshift && !self.vertica && !self.datavirtuality
    }

    fn root_is_table(&self) -> bool {
        self.query.is_some()
    }

    fn root_folds(&self) -> bool {
        self.fold
    }

    /// Every foreign key of the database, from `pg_constraint` (the evaluator keeps those among
    /// `tables`); the tables are named `schema.item`, as navigated.
    fn foreign_keys(&mut self, _tables: &[Vec<String>]) -> Result<Option<Vec<ForeignKey>>, ConnectError> {
        // the listing unnests key arrays, which Redshift's SQL lacks (its keys are informational);
        // Vertica's and Data Virtuality's catalogues are not PostgreSQL's
        if self.by_schema() {
            return Ok(None);
        }
        let r = self.with(|c| c.simple_query(sql::FOREIGN_KEYS, MAX_LISTING))?;
        Ok(Some(ForeignKey::from_rows(&r.rows, |schema, item| {
            vec![format!("{schema}.{item}")]
        })))
    }

    /// The database's node (the connector call's root) runs the query in that database, its
    /// markers turned into `$1`, `$2`… and its parameters bound to them
    /// (`bicraft_data::sql_params::placeholders`).
    fn native_query(
        &mut self,
        path: &[String],
        native: &NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        if self.vertica {
            // Microsoft Learn documents no native query for Vertica.Database
            return Err(unsupported(
                "Value.NativeQuery: bicraft runs no native query on Vertica.Database",
            ));
        }
        if self.datavirtuality {
            // Microsoft Learn documents no native query for DataVirtuality.Database
            return Err(unsupported(
                "Value.NativeQuery: bicraft runs no native query on DataVirtuality.Database",
            ));
        }
        if !path.is_empty() || self.query.is_some() {
            return Err(unsupported(
                "Value.NativeQuery: give the database (PostgreSQL.Database or AmazonRedshift.Database)",
            ));
        }
        if native.query.trim().is_empty() {
            return Err(unsupported("Value.NativeQuery: the query is empty"));
        }
        let bound = placeholders(
            &native.query,
            Lexis::Postgres,
            &native.parameters,
            &sql::parameter,
        )
        .map_err(unsupported)?;
        Ok(Some(Box::new(PgSource {
            server: self.server.clone(),
            server_text: self.server_text.clone(),
            database: self.database.clone(),
            query: Some(bound.query),
            params: bound.values,
            fold: native.fold,
            settings: self.settings.clone(),
            credentials: Arc::clone(&self.credentials),
            tls: self.tls.clone(),
            conn: None,
            pool: self.pool.clone(),
            key: None,
            told: self.told.clone(),
            listing: None,
            tables: HashMap::new(),
            keys: HashMap::new(),
            redshift: self.redshift,
            vertica: self.vertica,
            datavirtuality: self.datavirtuality,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_queries_run_on_the_database_with_their_parameters() {
        let c = PostgresConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let mut db = c
            .open(FUNCTION, &[Arg::Text("srv".into()), Arg::Text("db".into())])
            .unwrap();
        let q = |parameters: Arg| NativeQuery {
            query: "select 1 as n".into(),
            parameters,
            fold: true,
        };
        let mut native = db.native_query(&[], &q(Arg::Null)).unwrap().unwrap();
        assert!(native.root_is_table() && native.root_folds() && !native.folds_join());
        assert_eq!(
            native.native(&RemoteQuery::default()).unwrap().as_deref(),
            Some("select 1 as n")
        );
        // a record's fields bound to the `$n` that replace `@name`, a parameter it cannot send
        // refused
        let named = NativeQuery {
            query: "select @a as n".into(),
            ..q(Arg::Record(vec![("a".into(), Arg::Text("x".into()))]))
        };
        let mut native = db.native_query(&[], &named).unwrap().unwrap();
        assert_eq!(
            native.native(&RemoteQuery::default()).unwrap().as_deref(),
            Some("select $1 as n")
        );
        assert!(
            db.native_query(&[], &q(Arg::Record(vec![("a".into(), Arg::Other("Date"))])))
                .is_err()
        );
        assert!(db.native_query(&["public.t".into()], &q(Arg::Null)).is_err());
        assert!(sql::derived("select 1 -- c").ends_with("-- c\n) AS \"_\""));
    }

    #[test]
    fn options_are_checked() {
        let c = PostgresConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let open = |args: Vec<Arg>| c.open(FUNCTION, &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert!(open(vec![t("srv:5432"), t("db")]).is_ok());
        assert!(open(vec![t("srv"), t("db"), rec(vec![("Query", t("select 1"))])]).is_ok());
        assert!(
            open(vec![
                t("srv"),
                t("db"),
                rec(vec![("CreateNavigationProperties", Arg::Logical(false))])
            ])
            .is_ok()
        );
        assert!(
            open(vec![
                t("srv"),
                t("db"),
                rec(vec![("CommandTimeout", Arg::Duration(60_000))])
            ])
            .is_ok()
        );
        assert!(
            open(vec![
                t("srv"),
                t("db"),
                rec(vec![("CommandTimeout", Arg::Duration(5))])
            ])
            .is_err()
        );
        assert!(open(vec![t("srv"), t("db"), rec(vec![("Bogus", Arg::Null)])]).is_err());
        assert!(open(vec![t("srv"), t("db"), rec(vec![("Query", t(" "))])]).is_err());
        assert!(open(vec![t("srv"), t("")]).is_err());
        assert!(open(vec![t("a b"), t("db")]).is_err());
        assert!(open(vec![t("srv")]).is_err());
        assert!(c.handles("PostgreSQL.Database") && c.handles(AZURE_FUNCTION) && !c.handles("Sql.Database"));
        // Amazon Redshift's options: the driver version and batch size pass, anything else (an
        // Entra provider, PostgreSQL's Query) is refused
        let rs = |o: Vec<(&str, Arg)>| {
            c.open(REDSHIFT_FUNCTION, &[t("srv"), t("dev"), rec(o)])
                .map(|_| ())
        };
        assert!(
            rs(vec![
                ("Implementation", t("2.0")),
                ("BatchSize", Arg::Number(100.0))
            ])
            .is_ok()
        );
        for bad in [
            ("Implementation", t("1.0")),
            ("ProviderName", t("arn")),
            ("Query", t("select 1")),
        ] {
            assert!(rs(vec![bad]).is_err());
        }
        assert!(c.handles(REDSHIFT_FUNCTION));
        // Azure HorizonDB's one documented option, the command timeout, passes; PostgreSQL's
        // native query and relationship options are refused
        let hz = |o: Vec<(&str, Arg)>| {
            c.open(HORIZONDB_FUNCTION, &[t("srv"), t("db"), rec(o)])
                .map(|_| ())
        };
        assert!(hz(vec![("CommandTimeout", Arg::Duration(60_000))]).is_ok());
        for bad in [
            ("Query", t("select 1")),
            ("CreateNavigationProperties", Arg::Logical(false)),
        ] {
            assert!(hz(vec![bad]).is_err());
        }
        assert!(c.handles(HORIZONDB_FUNCTION));
        assert_eq!(format!("{:?}", Password::new("secret")), "Password(***)");
    }
}
