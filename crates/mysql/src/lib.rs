//! L3: the MySQL connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["mysql"]`), it runs the M function Power BI Desktop writes for
//! MySQL, `MySQL.Database(server, database, options)`, over MySQL's client/server protocol
//! ([`proto`]) on TCP, encrypted with TLS ([`tls`]) unless the caller turned encryption off,
//! signing in with a user name and password (`caching_sha2_password`, `mysql_native_password`,
//! or the password itself inside TLS; [`auth`]):
//!
//! - navigation: the tables and views the user may see, in every database but MySQL's own
//!   (`Name` `database.item`, `Schema`, `Item`, `Kind` `Table`/`View`), or in the connection's
//!   database only with `ReturnSingleDatabase = true`;
//! - the folded query of a table ([`bicraft_data::connect::RemoteQuery`]: columns, row filter,
//!   sort, row limit, grouping, left joins) as one `SELECT` ([`sql`]); `[Query = "…"]` runs the
//!   native statement as given, and nothing folds into it;
//! - the foreign keys among the navigated tables (`Tables.GetRelationships`), read from
//!   `information_schema.KEY_COLUMN_USAGE` ([`sql::FOREIGN_KEYS`]);
//! - MySQL types mapped to M types ([`types`]); server errors become catchable
//!   `DataSource.Error`s ("MySQL: 1146 (42S02): …"), a refused sign-in a credentials error.
//!
//! [`MySqlConnector::mariadb`] runs `MariaDB.Contents` over the same client (`allow_connectors:
//! ["mariadb"]`), navigated by `Name` and `Kind`: a database's tables and views, or without a
//! database the databases first (docs/formats/mysql.md, *MariaDB*).
//!
//! The MySQL connector also runs SingleStore's `SingleStoreODBC.Contents(server, database
//! [, options])` (Microsoft Learn's SingleStore connector page; SingleStore documents its wire
//! compatibility with MySQL): one database's tables and views, navigated by `Name` and `Kind` as
//! `MariaDB.Contents` with a database (docs/formats/mysql.md, *SingleStore*).
//!
//! Network access goes only to the server the query names. The credentials come from a
//! [`CredentialProvider`] the caller supplies, asked when the first connection opens; they are
//! never logged, displayed or written. See `docs/formats/data-sources.md`, *MySQL*.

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
pub mod proto;
pub mod server;
pub mod sql;
pub mod tls;
pub mod types;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bicraft_data::connect::{
    Arg, Chunks, ColumnChunks, ConnectError, ConnectErrorKind, Connector, ForeignKey, NativeQuery, NavEntry,
    RemoteColumn, RemoteQuery, RemoteRows, RemoteType, RemoteValue, RowsFolding, Source, TableKeys,
};
use bicraft_data::sql_params::{Lexis, placeholders};
use bicraft_data::sql_text;
use bicraft_data::told::Told;
use bicraft_env::deadline;
use rustls::ClientConfig;

use crate::conn::{Conn, ResultSet};
use crate::proto::Param;
use crate::types::ReadOptions;

/// Idle MySQL connections shared by the connectors of one session (`bicraft_data::pool`):
/// cloning shares them. A connection goes back when its last answer was read to the end
/// without an error outside a transaction, never one of a native query, and answers `COM_PING`
/// before reuse.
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
pub const USER_ENV: &str = "BICRAFT_MYSQL_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_MYSQL_PASSWORD";
pub const CA_FILE_ENV: &str = "BICRAFT_MYSQL_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_MYSQL_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_MYSQL_ENCRYPT";

/// The M function this connector runs.
pub const FUNCTION: &str = "MySQL.Database";
/// The M function of Power Query's Azure Database for MySQL connector (Microsoft Learn, "Azure
/// Database for MySQL"), run the same way over an encrypted connection only.
pub const AZURE_FUNCTION: &str = "AzureDatabaseForMySQL.Database";
/// The M function of Power Query's MariaDB connector (Microsoft Learn, "MariaDB"), run by
/// [`MySqlConnector::mariadb`] over the same protocol: `MariaDB.Contents(server[;database],
/// database?, CreateNavigationProperties?)`.
pub const MARIADB_FUNCTION: &str = "MariaDB.Contents";
/// The M function of Power Query's SingleStore connector (Microsoft Learn, "SingleStore"):
/// `SingleStoreODBC.Contents(ServerAddr, Database, options?)`, run by the MySQL connector over
/// the same protocol, SingleStore being wire-compatible with MySQL (SingleStore's documentation).
pub const SINGLESTORE_FUNCTION: &str = "SingleStoreODBC.Contents";
/// The environment variables of a MariaDB server's user and password.
pub const MARIADB_USER_ENV: &str = "BICRAFT_MARIADB_USER";
pub const MARIADB_PASSWORD_ENV: &str = "BICRAFT_MARIADB_PASSWORD";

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

/// A MySQL user and its password (empty when the account has none).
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
    /// Largest packet read (bytes): a row with all its values.
    pub max_packet_bytes: usize,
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
            max_packet_bytes: 512 << 20,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_MYSQL_CA_FILE` (a PEM file of CA certificates),
    /// `BICRAFT_MYSQL_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and `BICRAFT_MYSQL_ENCRYPT`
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

/// The MySQL connector ([`Connector`] named `mysql`), or MariaDB's (`mariadb`).
pub struct MySqlConnector {
    credentials: CredentialProvider,
    settings: Settings,
    tls: Mutex<Option<Arc<ClientConfig>>>,
    pool: Pool,
    told: Option<Told>,
    /// Runs `MariaDB.Contents` only (the connector named `mariadb`).
    mariadb: bool,
}

impl MySqlConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
            tls: Mutex::new(None),
            pool: Pool::default(),
            told: None,
            mariadb: false,
        }
    }

    /// The MariaDB connector: `MariaDB.Contents` over the same client, with its own credentials
    /// (asked with the server text before any `;database`).
    pub fn mariadb(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            mariadb: true,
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
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// Options of `MySQL.Database` that change nothing in the rows bicraft reads (navigation
/// columns of relationships).
const IGNORED_OPTIONS: &[&str] = &["CreateNavigationProperties", "NavigationPropertyNameGenerator"];

/// The code page of `TextEncoding.Utf8`, the only `Encoding` bicraft sends statements in.
const UTF8_CODE_PAGE: f64 = 65001.0;

fn logical(name: &str, v: &Arg) -> Result<Option<bool>, ConnectError> {
    match v {
        Arg::Null => Ok(None),
        Arg::Logical(b) => Ok(Some(*b)),
        _ => Err(unsupported(format!("{FUNCTION}: {name} must be a logical value"))),
    }
}

impl Connector for MySqlConnector {
    fn name(&self) -> &'static str {
        if self.mariadb { "mariadb" } else { "mysql" }
    }

    fn handles(&self, function: &str) -> bool {
        if self.mariadb {
            function == MARIADB_FUNCTION
        } else {
            function == FUNCTION || function == AZURE_FUNCTION || function == SINGLESTORE_FUNCTION
        }
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if self.mariadb {
            return self.open_mariadb(args);
        }
        if function == SINGLESTORE_FUNCTION {
            return self.open_singlestore(args);
        }
        let text = |i: usize, what: &str| match args.get(i) {
            Some(Arg::Text(t)) => Ok(t.clone()),
            _ => Err(unsupported(format!("{function}: the {what} must be text"))),
        };
        let server_text = text(0, "server")?;
        let server = server::parse(&server_text).map_err(unsupported)?;
        // Azure Database for MySQL takes encrypted connections only: nothing, not even a
        // scrambled password, goes to it over plain TCP
        if !self.settings.encrypt && (function == AZURE_FUNCTION || server::is_azure(&server.host)) {
            return Err(ConnectError::new(
                ConnectErrorKind::Network,
                format!(
                    "MySQL: `{}` is an Azure Database for MySQL server, which takes encrypted \
                     connections only; bicraft does not connect to it without TLS (unset \
                     {ENCRYPT_ENV}=0)",
                    server.host
                ),
            ));
        }
        let database = text(1, "database")?;
        if database.trim().is_empty() || database.chars().count() > 64 || database.contains('\0') {
            return Err(unsupported(format!(
                "{function}: the database name must be 1 to 64 characters"
            )));
        }
        if args.len() > 3 {
            return Err(unsupported(format!("{function} takes at most 3 arguments")));
        }
        let mut settings = self.settings.clone();
        let mut query = None;
        let mut read = ReadOptions::default();
        let mut single = false;
        match args.get(2) {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                for (name, v) in fields {
                    match (name.as_str(), v) {
                        ("Query", Arg::Text(q)) => query = Some(q.clone()),
                        ("Query", Arg::Null) => {}
                        ("CommandTimeout", v) => {
                            settings.command_timeout = bicraft_data::wire::duration(FUNCTION, name, v)?
                        }
                        ("ConnectionTimeout", v) => {
                            settings.connect_timeout = bicraft_data::wire::duration(FUNCTION, name, v)?
                        }
                        ("TreatTinyAsBoolean", v) => {
                            read.tiny_as_logical = logical(name, v)?.unwrap_or(true);
                        }
                        ("ReturnSingleDatabase", v) => single = logical(name, v)?.unwrap_or(false),
                        ("OldGuids" | "HierarchicalNavigation", v) => {
                            if logical(name, v)? == Some(true) {
                                return Err(unsupported(format!(
                                    "{function}: option `{name} = true` is not supported by bicraft"
                                )));
                            }
                        }
                        ("Encoding", Arg::Null) => {}
                        ("Encoding", Arg::Number(n)) if *n == UTF8_CODE_PAGE => {}
                        ("Encoding", _) => {
                            return Err(unsupported(format!(
                                "{function}: bicraft sends statements in UTF-8 only (Encoding = TextEncoding.Utf8)"
                            )));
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
        Ok(Box::new(MySqlSource {
            server,
            server_text,
            database,
            query,
            params: Vec::new(),
            fold: false,
            read,
            single,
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
            mariadb: false,
            singlestore: false,
        }))
    }
}

impl MySqlConnector {
    /// `MariaDB.Contents(server[;database], database?, CreateNavigationProperties?)` (Microsoft
    /// Learn's MariaDB connector page): with a database (the argument, else the server text's), its
    /// tables and views; without one, the databases, each holding its tables and views.
    fn open_mariadb(&self, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let f = MARIADB_FUNCTION;
        if args.is_empty() || args.len() > 3 {
            return Err(unsupported(format!("{f} takes 1 to 3 arguments")));
        }
        let Some(Arg::Text(text)) = args.first() else {
            return Err(unsupported(format!("{f}: the server must be text")));
        };
        let (server_text, named) = server::split_mariadb(text);
        let server = server::parse(server_text).map_err(unsupported)?;
        let given = match args.get(1) {
            None | Some(Arg::Null) => None,
            Some(Arg::Text(d)) => Some(d.trim()).filter(|d| !d.is_empty()),
            Some(_) => return Err(unsupported(format!("{f}: the database must be text or null"))),
        };
        let database = match (named, given) {
            (Some(a), Some(b)) if a != b => {
                return Err(unsupported(format!(
                    "{f}: the server text names the database `{a}` and the database argument `{b}`"
                )));
            }
            (a, b) => b.or(a).unwrap_or_default().to_string(),
        };
        if database.chars().count() > 64 || database.contains('\0') {
            return Err(unsupported(format!(
                "{f}: the database name must be at most 64 characters"
            )));
        }
        // CreateNavigationProperties: no relationship columns are made either way
        match args.get(2) {
            None | Some(Arg::Null | Arg::Logical(_)) => {}
            Some(_) => {
                return Err(unsupported(format!(
                    "{f}: CreateNavigationProperties must be a logical value"
                )));
            }
        }
        Ok(Box::new(MySqlSource {
            server,
            server_text: server_text.trim().to_string(),
            single: !database.is_empty(),
            database,
            query: None,
            params: Vec::new(),
            fold: false,
            read: ReadOptions::default(),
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
            mariadb: true,
            singlestore: false,
        }))
    }

    /// `SingleStoreODBC.Contents(ServerAddr, Database, options?)` (Microsoft Learn's SingleStore
    /// connector page: a server address such as `127.0.0.1:3306`, a database, an options record
    /// with no documented field): the database's tables and views, navigated by `Name` and
    /// `Kind` as `MariaDB.Contents` with a database. A DSN or an ODBC connection string is
    /// refused: bicraft reads no ODBC data source.
    fn open_singlestore(&self, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let f = SINGLESTORE_FUNCTION;
        if args.len() < 2 || args.len() > 3 {
            return Err(unsupported(format!("{f} takes 2 or 3 arguments")));
        }
        let Some(Arg::Text(server_text)) = args.first() else {
            return Err(unsupported(format!("{f}: the server must be text")));
        };
        if server_text.contains('=') {
            return Err(unsupported(format!(
                "{f}: the server is a host or host:port; bicraft reads no ODBC data source name or \
                 connection string"
            )));
        }
        let server = server::parse(server_text).map_err(unsupported)?;
        let database = match args.get(1) {
            Some(Arg::Text(d)) => d.trim().to_string(),
            _ => return Err(unsupported(format!("{f}: the database must be text"))),
        };
        if database.is_empty() || database.chars().count() > 64 || database.contains('\0') {
            return Err(unsupported(format!(
                "{f}: the database name must be 1 to 64 characters"
            )));
        }
        match args.get(2) {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                if let Some((name, _)) = fields.first() {
                    return Err(unsupported(format!(
                        "{f}: option `{name}` is not supported (Learn documents no option for \
                         SingleStore)"
                    )));
                }
            }
            Some(_) => return Err(unsupported(format!("{f}: the options must be a record"))),
        }
        Ok(Box::new(MySqlSource {
            server,
            server_text: server_text.trim().to_string(),
            single: true,
            database,
            query: None,
            params: Vec::new(),
            fold: false,
            read: ReadOptions::default(),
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
            mariadb: true,
            singlestore: true,
        }))
    }
}

/// A table or view the user may read.
#[derive(Debug, Clone)]
struct Object {
    schema: String,
    item: String,
    view: bool,
}

/// The navigation tree and queries of one connector call.
struct MySqlSource {
    server: server::Server,
    server_text: String,
    database: String,
    query: Option<String>,
    /// The values bound to the `?` of `query` (`Value.NativeQuery`); with some, every statement
    /// built on the query is a prepared statement.
    params: Vec<Param>,
    /// `Value.NativeQuery` with `EnableFolding = true`: later steps fold over the query.
    fold: bool,
    read: ReadOptions,
    /// `ReturnSingleDatabase`: list only the connection's database.
    single: bool,
    settings: Settings,
    credentials: CredentialProvider,
    tls: Option<Arc<ClientConfig>>,
    conn: Option<Conn>,
    /// Where `conn` goes when the source is dropped.
    pool: Pool,
    /// `conn`'s key in `pool`; `None`: it does not go back (a native query's).
    key: Option<u64>,
    /// What the server said to the other sources of the question ([`MySqlSource::shared`]).
    told: Option<Told>,
    listing: Option<Vec<Object>>,
    /// Columns of a table by its quoted name.
    tables: HashMap<String, Vec<RemoteColumn>>,
    /// What the catalog says of a table, by its quoted name.
    keys: HashMap<String, TableKeys>,
    /// `MariaDB.Contents`: navigated by `Name` and `Kind`, the databases first when the call
    /// names none (`database` empty).
    mariadb: bool,
    /// `SingleStoreODBC.Contents` (navigated as `MariaDB.Contents` with a database): messages
    /// name SingleStore.
    singlestore: bool,
}

/// Most navigation entries listed.
const MAX_LISTING: usize = 100_000;

/// Most columns of a table read from `information_schema.COLUMNS` (MySQL's limit is 4 096).
const MAX_COLUMNS: usize = 10_000;

fn text_at(row: &[RemoteValue], i: usize) -> Option<String> {
    match row.get(i) {
        Some(RemoteValue::Text(t)) => Some(t.clone()),
        _ => None,
    }
}

impl MySqlSource {
    /// The product messages name.
    fn product(&self) -> &'static str {
        match (self.singlestore, self.mariadb) {
            (true, _) => "SingleStore",
            (_, true) => "MariaDB",
            _ => "MySQL",
        }
    }

    /// A `MariaDB.Contents` call without a database: its navigation lists the databases first.
    fn by_database(&self) -> bool {
        self.mariadb && self.database.is_empty()
    }

    /// `f` of what a connection to the server is opened with.
    fn target<T>(
        &self,
        f: impl FnOnce(&conn::Target<'_>) -> Result<T, ConnectError>,
    ) -> Result<T, ConnectError> {
        let credential = (self.credentials)(&self.server_text)
            .map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?;
        f(&conn::Target {
            host: &self.server.host,
            port: self.server.port,
            user: &credential.user,
            password: credential.password.text(),
            database: &self.database,
            tls: self.tls.clone(),
            connect_timeout: self.settings.connect_timeout,
            command_timeout: self.settings.command_timeout,
            max_packet: self.settings.max_packet_bytes,
            max_value: self.settings.max_value_bytes,
        })
    }

    /// What a connection to `target` is opened with and what stays with it.
    fn signed_in(&self, target: &conn::Target<'_>) -> impl Hash {
        let s = &self.settings;
        (
            (
                target.host,
                target.port,
                target.database,
                target.user,
                target.password,
            ),
            (target.tls.is_some(), s.trust_server_certificate, &s.extra_roots),
            (target.command_timeout, target.max_packet, target.max_value),
        )
    }

    /// The answer of the server to `what`: the one another source of the same question had under the same sign-in,
    /// options and native query, else that of `ask`.
    fn shared<T: Clone + Send + Sync + 'static>(
        &mut self,
        what: &str,
        ask: impl FnOnce(&mut Self) -> Result<T, ConnectError>,
    ) -> Result<T, ConnectError> {
        let Some(told) = self.told.clone() else {
            return ask(self);
        };
        // (a value bound to the query is no key: a double has no hash but its text's)
        let bound = format!("{:?}", self.params);
        let read = (self.read, self.single, self.mariadb, self.singlestore);
        let key = self.target(|t| Ok(told.key(&("mysql", self.signed_in(t), read, (&self.query, &bound)))));
        // (without credentials, `ask` says so)
        let Ok(key) = key else {
            return ask(self);
        };
        told.ask(key, what, || ask(self))
    }

    /// Lets go of the connection, in the middle of an answer. Where nobody waits for the statement any more, the
    /// server is told so, on a connection of its own: else it goes on until it has rows to send. (`KILL QUERY`
    /// passes over a statement not begun yet.)
    fn leave(&mut self) {
        let Some(running) = self.conn.take().and_then(|mut c| c.given_up()) else {
            return;
        };
        let read = conn::Reading {
            options: self.read,
            logical: &[],
        };
        deadline::tell(|| {
            let _ = self.target(|t| {
                let t = conn::Target {
                    connect_timeout: deadline::TELL_FOR,
                    command_timeout: deadline::TELL_FOR,
                    tls: t.tls.clone(),
                    ..*t
                };
                conn::open(&t)?.query(&format!("KILL CONNECTION {running}"), &[], 1, read)
            });
        });
    }

    fn connect(&mut self) -> Result<&mut Conn, ConnectError> {
        if self.conn.is_none() {
            let (conn, key) = self.target(|target| {
                // a native query may change the session: its connection is its own
                let key = self
                    .query
                    .is_none()
                    .then(|| self.pool.0.key(&self.signed_in(target)));
                let reused = key.and_then(|k| self.pool.0.take(k));
                let conn = match reused {
                    Some(c) => c,
                    None => conn::open(target)?,
                };
                Ok((conn, key))
            })?;
            self.conn = Some(conn);
            self.key = key;
        }
        self.conn
            .as_mut()
            .ok_or_else(|| ConnectError::new(ConnectErrorKind::Network, "MySQL: no connection"))
    }

    /// The `TINYINT(1)` columns read as `logical` that the answer of `q` does not say are
    /// ([`conn::Reading::logical`]): those of the tables a union reads, or of the rows of another
    /// query, joined or not.
    fn logical(&mut self, q: &RemoteQuery) -> Result<Vec<String>, ConnectError> {
        if q.rows.is_some() || !q.join_rows.is_empty() {
            let (_, columns) = self.select_columns(q)?;
            let logical = columns.into_iter().filter(|c| c.ty == RemoteType::Logical);
            return Ok(logical.map(|c| c.name).collect());
        }
        if q.union.is_empty() || q.group.is_some() {
            return Ok(Vec::new());
        }
        let name = self.table(&q.table)?;
        let columns = q.own_columns(self.table_columns(&name)?);
        Ok(columns
            .into_iter()
            .filter(|c| c.ty == RemoteType::Logical)
            .map(|c| c.name)
            .collect())
    }

    /// Runs `sql` on the connection, with the native query's values bound when it is built on
    /// the query (`bound`), its `logical` columns read as such ([`conn::Reading`]); a failure other
    /// than a server error drops the connection.
    fn run(
        &mut self,
        sql: &str,
        bound: bool,
        max_rows: usize,
        logical: &[String],
    ) -> Result<ResultSet, ConnectError> {
        let read = conn::Reading {
            options: self.read,
            logical,
        };
        let params = if bound { self.params.clone() } else { Vec::new() };
        let r = self.connect()?.query(sql, &params, max_rows, read);
        if let Err(e) = &r
            && e.kind != ConnectErrorKind::DataSource
        {
            self.leave();
        }
        r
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
        let text = if self.single {
            sql::OBJECTS_ONE
        } else {
            sql::OBJECTS
        };
        let r = self.run(text, false, MAX_LISTING, &[])?;
        Ok(r.rows
            .iter()
            .filter_map(|row| {
                Some(Object {
                    schema: text_at(row, 0)?,
                    item: text_at(row, 1)?,
                    view: text_at(row, 2)?.eq_ignore_ascii_case("VIEW"),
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
        let product = self.product();
        let (by_database, mariadb) = (self.by_database(), self.mariadb);
        let list = self.objects()?;
        let o = match (mariadb, by_database, path) {
            (false, _, [name]) => list.iter().find(|o| format!("{}.{}", o.schema, o.item) == *name),
            (true, true, [db, name]) => list.iter().find(|o| o.schema == *db && o.item == *name),
            (true, false, [name]) => list.iter().find(|o| o.item == *name),
            _ => {
                return Err(unsupported(format!(
                    "this {product} navigation path is not a table"
                )));
            }
        }
        .ok_or_else(|| {
            ConnectError::new(
                ConnectErrorKind::DataSource,
                format!("{product}: no table or view `{}`", path.join(".")),
            )
        })?;
        Ok(sql::path(&[&o.schema, &o.item]))
    }

    fn table_columns(&mut self, name: &str) -> Result<Vec<RemoteColumn>, ConnectError> {
        if let Some(c) = self.tables.get(name) {
            return Ok(c.clone());
        }
        let bound = self.query.as_ref().is_some_and(|q| sql::derived(q) == name);
        let mut cols = self.shared(&format!("columns of {name}"), |s| {
            s.run(&sql::columns(name), bound, 0, &[]).map(|r| r.columns)
        })?;
        if !bound {
            self.collations(name, &mut cols);
        }
        self.tables.insert(name.to_string(), cols.clone());
        Ok(cols)
    }

    /// The text columns of the table or view named `name` (quoted) that MySQL compares exactly,
    /// from their collations in `information_schema.COLUMNS` (a result's column descriptions give
    /// the connection's, not the column's): [`types::collated`]. A failure, or a table that is
    /// not listed, leaves `cols` as they are (their text not compared exactly).
    fn collations(&mut self, name: &str, cols: &mut [RemoteColumn]) {
        if !cols.iter().any(|c| c.ty == RemoteType::Text) {
            return;
        }
        let Ok(list) = self.objects() else {
            return;
        };
        let Some(o) = list.iter().find(|o| sql::path(&[&o.schema, &o.item]) == name) else {
            return;
        };
        let text = sql::collations(&o.schema, &o.item);
        let Ok(rows) = self.shared(&format!("collations of {name}"), |s| {
            s.run(&text, false, MAX_COLUMNS, &[]).map(|r| r.rows)
        }) else {
            return;
        };
        for row in &rows {
            let (Some(column), Some(charset), Some(collation)) =
                (text_at(row, 0), text_at(row, 1), text_at(row, 2))
            else {
                continue;
            };
            if let Some(c) = cols.iter_mut().find(|c| c.name == column) {
                types::collated(c, &charset, &collation);
            }
        }
    }

    /// The statement that reads `q`'s rows: the native query, or the folded one.
    fn statement(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        if q.table.is_empty() && !(self.fold && !NativeQuery::plain(q)) {
            return self
                .query
                .clone()
                .ok_or_else(|| unsupported("a MySQL navigation table has no rows"));
        }
        self.select(q)
    }

    /// The statement of a folded query, with the tables it joins.
    fn select(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        self.select_columns(q).map(|(text, _)| text)
    }

    /// The statement of a folded query, and the columns of its rows, which another may read
    /// ([`RemoteQuery::rows`], [`RemoteQuery::join_rows`]).
    fn select_columns(&mut self, q: &RemoteQuery) -> Result<(String, Vec<RemoteColumn>), ConnectError> {
        let failed = |e: String| ConnectError::new(ConnectErrorKind::DataSource, e);
        let one = sql::one_level(q);
        let (q, distinct) = match &one {
            Some((q, column)) => (q, Some(column.as_str())),
            None => (q, None),
        };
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
        let cols = q.own_columns(all);
        if !q.union.is_empty() {
            let mut names = Vec::with_capacity(q.union.len());
            for b in &q.union {
                names.push(self.table(&b.table)?);
            }
            name = sql::union(q, &names).map_err(failed)?;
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
        let text = sql::select_distinct(q, &name, &cols, &joined, distinct).map_err(failed)?;
        let columns = sql_text::output(q, &cols, &joined).map_err(failed)?;
        Ok((text, columns))
    }

    /// `MariaDB.Contents`' navigation, by `Name` and `Kind`: without a database, the databases
    /// that hold a table or view the user may see (`Kind` `Database`), then each one's tables and
    /// views; with one, its tables and views (`Kind` `Table` or `View`).
    fn list_mariadb(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        let entry = |name: &str, kind: &str, leaf: bool| NavEntry {
            name: name.to_string(),
            kind: kind.to_string(),
            leaf,
            fields: Vec::new(),
        };
        let table = |o: &Object| entry(&o.item, if o.view { "View" } else { "Table" }, true);
        let by_database = self.by_database();
        let list = self.objects()?;
        Ok(match (by_database, path) {
            (true, []) => {
                // in the listing's order; names differing only in case may interleave in it
                let mut seen = std::collections::HashSet::new();
                list.iter()
                    .filter(|o| seen.insert(o.schema.as_str()))
                    .map(|o| entry(&o.schema, "Database", false))
                    .collect()
            }
            (true, [db]) => list.iter().filter(|o| o.schema == *db).map(table).collect(),
            (false, []) => list.iter().map(table).collect(),
            _ => {
                return Err(unsupported(format!(
                    "this {} navigation path has no children",
                    self.product()
                )));
            }
        })
    }
}

impl Drop for MySqlSource {
    /// The connection goes back to the pool when it waits for a statement.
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

impl Source for MySqlSource {
    fn lookup(
        &mut self,
        _path: &[String],
        _name: &str,
        _kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if self.mariadb {
            return self.list_mariadb(path);
        }
        if !path.is_empty() {
            return Err(unsupported("this MySQL navigation path has no children"));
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

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        if path.is_empty() && !self.mariadb {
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

    fn cents(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let name = self.table(path)?;
        let list = self.objects()?;
        let Some(o) = list.iter().find(|o| sql::path(&[&o.schema, &o.item]) == name) else {
            return Ok(Vec::new());
        };
        let text = sql::cents(&o.schema, &o.item);
        let rows = self.shared(&format!("cents of {name}"), |s| {
            s.run(&text, false, MAX_COLUMNS, &[]).map(|r| r.rows)
        })?;
        Ok(rows.iter().filter_map(|r| text_at(r, 0)).collect())
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if q.table.is_empty() && !(self.fold && !NativeQuery::plain(q)) {
            let Some(native) = self.query.clone() else {
                return Err(unsupported("a MySQL navigation table has no rows"));
            };
            return self.run(&native, true, max_rows, &[]).map(rows);
        }
        let text = self.select(q)?;
        let logical = self.logical(q)?;
        self.run(&text, true, max_rows, &logical).map(rows)
    }

    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let text = self.statement(q)?;
        let logical = self.logical(q)?;
        let read = conn::Reading {
            options: self.read,
            logical: &logical,
        };
        let params = self.params.clone();
        let mut chunks = Chunks::new(chunk);
        let r = self
            .connect()?
            .query_each(&text, &params, max_rows, read, &mut |cols, row| {
                chunks.row(cols, row)
            });
        if chunks.failed() || r.as_ref().is_err_and(|e| e.kind != ConnectErrorKind::DataSource) {
            // a failure other than a server error, or stopped in the middle of an answer: the
            // connection is not reused
            self.leave();
        }
        chunks.finish(r?)
    }

    /// Each value of a row decoded from the packet into its column (G139).
    fn fetch_columns(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        out: &mut ColumnChunks<'_>,
    ) -> Result<(), ConnectError> {
        let text = self.statement(q)?;
        let logical = self.logical(q)?;
        let read = conn::Reading {
            options: self.read,
            logical: &logical,
        };
        let params = self.params.clone();
        let r = self.connect()?.query_columns(&text, &params, max_rows, read, out);
        if out.failed() || r.as_ref().is_err_and(|e| e.kind != ConnectErrorKind::DataSource) {
            // a failure other than a server error, or stopped in the middle of an answer: the
            // connection is not reused
            self.leave();
        }
        out.finish(r?)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        if q.table.is_empty() && !(self.fold && !NativeQuery::plain(q)) {
            return Ok(self.query.clone());
        }
        self.select(q).map(Some)
    }

    fn folds_sort(&self) -> bool {
        true
    }

    fn folds_group(&self) -> bool {
        true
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
        self.folds_join()
    }

    fn named_within(&mut self, path: &[String]) -> Result<Option<String>, ConnectError> {
        if !(self.folds_join()) {
            return Ok(None);
        }
        self.table(path).map(Some)
    }

    fn folds_any_case(&self) -> bool {
        self.folds_upper_key()
    }

    fn folds_products(&self) -> bool {
        true
    }

    fn folds_having(&self) -> bool {
        true
    }

    /// A joined table with a limit is not merged into the statement: the server keeps its rows
    /// and indexes them by the key, whether the table has an index or not.
    fn folds_join_limit(&self) -> bool {
        self.query.is_none()
    }

    /// The `_bin` collations order by code point (`utf8mb4_bin` padding with spaces).
    fn folds_text_order(&self) -> bool {
        true
    }

    fn folds_join(&self) -> bool {
        self.query.is_none()
    }

    /// Not on SingleStore, which does not say its unique keys are enforced.
    fn folds_rows(&self) -> Option<RowsFolding> {
        (self.query.is_none() && !self.singlestore).then_some(RowsFolding {
            average: true,
            mixed_decimals: true,
            ..RowsFolding::default()
        })
    }

    /// From MySQL 8.0 and MariaDB 10.2, which have window functions.
    fn folds_fill(&mut self) -> Result<bool, ConnectError> {
        Ok(self.connect()?.has_windows())
    }

    fn table_keys(&mut self, path: &[String]) -> Result<TableKeys, ConnectError> {
        let name = self.table(path)?;
        if let Some(k) = self.keys.get(&name) {
            return Ok(k.clone());
        }
        let list = self.objects()?;
        let Some(o) = list.iter().find(|o| sql::path(&[&o.schema, &o.item]) == name) else {
            return Ok(TableKeys::default());
        };
        let text = sql::table_keys(&o.schema, &o.item);
        let mut keys = match self.run(&text, false, MAX_LISTING, &[]) {
            Ok(r) => TableKeys::from_rows(&r.rows),
            Err(e) if e.kind == ConnectErrorKind::DataSource => TableKeys::default(),
            Err(e) => return Err(e),
        };
        // a zero date is null for M
        let columns = self.table_columns(&name)?;
        keys.not_null.retain(|n| {
            columns
                .iter()
                .any(|c| c.name == *n && !matches!(c.ty, RemoteType::Date | RemoteType::DateTime))
        });
        self.keys.insert(name, keys.clone());
        Ok(keys)
    }

    fn folds_upper_key(&self) -> bool {
        self.query.is_none()
    }

    fn folds_union(&self) -> bool {
        self.query.is_none()
    }

    fn root_is_table(&self) -> bool {
        self.query.is_some()
    }

    fn root_folds(&self) -> bool {
        self.fold
    }

    /// The foreign keys of the databases the navigation lists, from
    /// `information_schema.KEY_COLUMN_USAGE` (the evaluator keeps those among `tables`); the
    /// tables are named `database.item`, as navigated.
    fn foreign_keys(&mut self, _tables: &[Vec<String>]) -> Result<Option<Vec<ForeignKey>>, ConnectError> {
        let text = if self.single {
            sql::FOREIGN_KEYS_ONE
        } else {
            sql::FOREIGN_KEYS
        };
        let r = self.run(text, false, MAX_LISTING, &[])?;
        let (mariadb, by_database, database) = (self.mariadb, self.by_database(), &self.database);
        Ok(Some(ForeignKey::from_rows(&r.rows, |schema, item| {
            match (mariadb, by_database) {
                (true, true) => vec![schema.to_string(), item.to_string()],
                // a table of another database is not among the navigated ones
                (true, false) if schema == database => vec![item.to_string()],
                _ => vec![format!("{schema}.{item}")],
            }
        })))
    }

    /// The database's node (the connector call's root) runs the query in that database: without
    /// parameters as written; with some, its markers turned into `?` and the query (and every
    /// statement folded over it) run as a prepared statement with the values bound
    /// (`bicraft_data::sql_params::placeholders`).
    fn native_query(
        &mut self,
        path: &[String],
        native: &NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        if !path.is_empty() || self.query.is_some() || self.by_database() {
            return Err(unsupported(if self.singlestore {
                "Value.NativeQuery: give the SingleStore database (SingleStoreODBC.Contents)"
            } else if self.mariadb {
                "Value.NativeQuery: give the MariaDB database (MariaDB.Contents with a database)"
            } else {
                "Value.NativeQuery: give the MySQL database (MySQL.Database)"
            }));
        }
        if native.query.trim().is_empty() {
            return Err(unsupported("Value.NativeQuery: the query is empty"));
        }
        let bound = placeholders(&native.query, Lexis::MySql, &native.parameters, &sql::parameter)
            .map_err(unsupported)?;
        Ok(Some(Box::new(MySqlSource {
            server: self.server.clone(),
            server_text: self.server_text.clone(),
            database: self.database.clone(),
            query: Some(bound.query),
            params: bound.values,
            fold: native.fold,
            read: self.read,
            single: self.single,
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
            mariadb: self.mariadb,
            singlestore: self.singlestore,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_queries_run_on_the_database_with_their_parameters() {
        let c = MySqlConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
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
        // a record's fields bound to the `?` that replace `@name`, a parameter it cannot send
        // refused
        let named = NativeQuery {
            query: "select @a as n".into(),
            ..q(Arg::Record(vec![("a".into(), Arg::Text("x".into()))]))
        };
        let mut native = db.native_query(&[], &named).unwrap().unwrap();
        assert_eq!(
            native.native(&RemoteQuery::default()).unwrap().as_deref(),
            Some("select ? as n")
        );
        assert!(
            db.native_query(&[], &q(Arg::Record(vec![("a".into(), Arg::Other("Date"))])))
                .is_err()
        );
        assert!(db.native_query(&["public.t".into()], &q(Arg::Null)).is_err());
        assert!(sql::derived("select 1 -- c").ends_with("-- c\n) AS `_`"));
    }

    #[test]
    fn options_are_checked() {
        let c = MySqlConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let open = |args: Vec<Arg>| c.open(FUNCTION, &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert!(open(vec![t("srv:3307"), t("db")]).is_ok());
        assert!(open(vec![t("srv"), t("db"), rec(vec![("Query", t("select 1"))])]).is_ok());
        for ok in [
            ("CreateNavigationProperties", Arg::Logical(false)),
            ("CommandTimeout", Arg::Duration(60_000)),
            ("ConnectionTimeout", Arg::Duration(5_000)),
            ("TreatTinyAsBoolean", Arg::Logical(false)),
            ("ReturnSingleDatabase", Arg::Logical(true)),
            ("OldGuids", Arg::Logical(false)),
            ("HierarchicalNavigation", Arg::Logical(false)),
            ("Encoding", Arg::Number(65001.0)),
        ] {
            assert!(
                open(vec![t("srv"), t("db"), rec(vec![ok.clone()])]).is_ok(),
                "{ok:?}"
            );
        }
        for bad in [
            ("CommandTimeout", Arg::Duration(5)),
            ("OldGuids", Arg::Logical(true)),
            ("HierarchicalNavigation", Arg::Logical(true)),
            ("Encoding", Arg::Number(1252.0)),
            ("TreatTinyAsBoolean", t("yes")),
            ("Bogus", Arg::Null),
            ("Query", t(" ")),
        ] {
            assert!(
                open(vec![t("srv"), t("db"), rec(vec![bad.clone()])]).is_err(),
                "{bad:?}"
            );
        }
        assert!(open(vec![t("srv"), t("")]).is_err());
        assert!(open(vec![t("a b"), t("db")]).is_err());
        assert!(open(vec![t("srv")]).is_err());
        assert!(
            c.handles("MySQL.Database") && c.handles(AZURE_FUNCTION) && !c.handles("PostgreSQL.Database")
        );
        // SingleStore: a server and a database, an empty options record; a DSN or connection
        // string, a missing database or any option is refused
        let ss = |args: Vec<Arg>| c.open(SINGLESTORE_FUNCTION, &args).map(|_| ());
        assert!(c.handles(SINGLESTORE_FUNCTION));
        assert!(ss(vec![t("127.0.0.1:3306"), t("shop")]).is_ok());
        assert!(ss(vec![t("srv"), t("shop"), rec(vec![])]).is_ok());
        for bad in [
            vec![t("DSN=shop"), t("shop")],
            vec![t("SERVER=srv;PORT=3306"), t("shop")],
            vec![t("srv"), t(" ")],
            vec![t("srv")],
            vec![t("srv"), t("shop"), rec(vec![("Query", t("select 1"))])],
            vec![t("srv"), t("shop"), Arg::Logical(true)],
        ] {
            assert!(ss(bad.clone()).is_err(), "{bad:?}");
        }
        assert_eq!(format!("{:?}", Password::new("secret")), "Password(***)");
    }
}
