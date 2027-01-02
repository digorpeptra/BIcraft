//! L3: the SQL Server connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["sqlserver"]`), it runs the M functions Power BI Desktop
//! writes for SQL Server, `Sql.Database(server, database, options)` and
//! `Sql.Databases(server, options)`, over **TDS 7.4** ([MS-TDS], Microsoft's public Open
//! Specification) on TCP, always encrypted with TLS ([`tls`]), with SQL Server, Windows or Microsoft Entra authentication:
//!
//! - navigation: the database's user tables and views (`Name` `schema.item`, the bare item in
//!   `dbo`, as Desktop's Navigator shows them, `Schema`, `Item`,
//!   `Kind` `Table`/`View`), or its schemas then their tables with `HierarchicalNavigation =
//!   true`; `Sql.Databases` lists the databases first (`Kind = "Database"`);
//! - the folded query of a table ([`bicraft_data::connect::RemoteQuery`]: columns, row filter,
//!   sort, row limit) as one `SELECT` ([`sql`]); `[Query = "…"]` runs the native query as given,
//!   and nothing folds into it;
//! - the foreign keys among the navigated tables (`Tables.GetRelationships`), read from
//!   `sys.foreign_keys` and `sys.foreign_key_columns` ([`sql::foreign_keys`]);
//! - SQL Server types mapped to M types ([`types`]); server errors become catchable
//!   `DataSource.Error`s ("Microsoft SQL: …"), a refused login a credentials error.
//!
//! Network access goes only to the server the query names (and its SQL Server Browser on UDP
//! 1434 for a named instance without a port, or the host an Azure SQL gateway routes to). The
//! credentials come from a [`CredentialProvider`] the caller supplies, asked when the first
//! connection opens; they are never logged, displayed or written. Besides SQL Server logins, it
//! logs in with a Microsoft Entra access token (`FEDAUTH`, [`Credential::AccessToken`]) and with
//! Windows authentication (NTLM: as the signed-in Windows user through Windows' SSPI, or with a
//! domain account's name and password on any OS).
//!
//! It also runs `CommonDataService.Database(server, options)`, Power Query's Dataverse connector,
//! over the environment's TDS endpoint (`<org>.crm.dynamics.com`, port 1433): Microsoft Entra
//! sign-in only, the flat list of the environment's tables (schema `dbo`, by logical name),
//! folded `SELECT`s, and native queries limited to the read-only subset Dataverse's SQL takes
//! ([`sql::dataverse_refusal`]).
//!
//! And Microsoft Fabric's `Fabric.Warehouse(options?)`, `Lakehouse.Contents(options?)` and
//! `FabricSql.Contents(options?)`: the workspaces and items listed through the Fabric REST API,
//! then each item's tables over its TDS endpoint; and `OneLake.SqlAnalytics(workspace, database,
//! artifactType, options?)`, one item's tables ([`fabric`]). Its [`synapse::SynapseConnector`]
//! (named `synapse`) runs `Synapse.Contents(option?)`: the Azure Synapse Analytics workspaces
//! Azure Resource Manager lists, their SQL pools, then a pool's databases and tables over TDS.
//! `PowerBI.Datamarts(server)` reads a Power BI datamart's TDS endpoint as `Sql.Databases`, with a
//! Microsoft Entra token only ([`datamarts`]).
//! See `docs/formats/tds.md`, `docs/formats/fabric.md` and `docs/formats/synapse-workspace.md`.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod codepage;
mod conn;
pub mod datamarts;
pub mod fabric;
mod login;
mod packet;
pub mod server;
pub mod sql;
mod sspi;
pub mod synapse;
pub mod tls;
pub mod token;
pub mod types;
mod wire;

#[cfg(feature = "fake-server")]
pub mod fake;
#[cfg(feature = "fake-server")]
pub mod fake_fabric;

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bicraft_data::connect::{
    Arg, ColumnChunks, ConnectError, ConnectErrorKind, Connector, ForeignKey, NativeQuery, NavEntry,
    RemoteColumn, RemoteQuery, RemoteRows, RowsFolding, Source, TableKeys,
};
use bicraft_data::told::Told;
use rustls::ClientConfig;

use crate::conn::{Conn, Opened, ResultSet};
use crate::token::Column;

/// Idle SQL Server connections shared by the connectors of one session (`bicraft_data::pool`):
/// cloning shares them. A connection goes back when its last answer was read to the end
/// without an error outside a transaction, never one of a native query, and answers
/// `SELECT 1` before reuse.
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
pub const USER_ENV: &str = "BICRAFT_SQLSERVER_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_SQLSERVER_PASSWORD";
pub const CA_FILE_ENV: &str = "BICRAFT_SQLSERVER_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_SQLSERVER_TRUST_SERVER_CERTIFICATE";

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

/// How to log in.
#[derive(Debug, Clone)]
pub enum Credential {
    /// SQL Server authentication: a login and its password.
    Sql { user: String, password: Password },
    /// Windows authentication as the signed-in Windows user (Windows' SSPI, NTLM).
    Windows,
    /// Windows authentication with a domain account (NTLMv2, any OS): `user`, with its `domain`
    /// when given apart.
    WindowsAccount {
        domain: Option<String>,
        user: String,
        password: Password,
    },
    /// A Microsoft Entra ID access token for Azure SQL (`FEDAUTH`), from the caller's sign-in.
    AccessToken(Password),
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
    /// Accept any server certificate (still encrypted, but not authenticated).
    pub trust_server_certificate: bool,
    /// More trusted CA certificates (DER), beside the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest single value read (bytes).
    pub max_value_bytes: usize,
    /// Wait for the SQL Server Browser's answer.
    pub browser_timeout: Duration,
    /// The Fabric REST API's base URL ([`fabric::API`]; a loopback `http://` URL for tests).
    pub fabric_api: String,
    /// Azure Resource Manager's base URL ([`synapse::ARM`]; a loopback `http://` URL for tests).
    pub arm_api: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            command_timeout: Duration::from_secs(10 * 60),
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            max_value_bytes: 256 << 20,
            browser_timeout: Duration::from_secs(3),
            fabric_api: fabric::API.to_string(),
            arm_api: synapse::ARM.to_string(),
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_SQLSERVER_CA_FILE` (a PEM file of CA certificates) and
    /// `BICRAFT_SQLSERVER_TRUST_SERVER_CERTIFICATE` (`1`/`true`) applied.
    pub fn from_env() -> Result<Self, String> {
        let mut s = Self::default();
        if let Ok(v) = bicraft_env::var(TRUST_ENV) {
            s.trust_server_certificate =
                matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes");
        }
        if let Some(path) = bicraft_env::var_os(CA_FILE_ENV).filter(|p| !p.is_empty()) {
            let text = std::fs::read(&path).map_err(|e| format!("{CA_FILE_ENV}: {e}"))?;
            s.extra_roots = tls::pem_certificates(&text).map_err(|e| format!("{CA_FILE_ENV}: {e}"))?;
        }
        Ok(s)
    }
}

/// The SQL Server connector ([`Connector`] named `sqlserver`).
pub struct SqlServerConnector {
    credentials: CredentialProvider,
    settings: Settings,
    tls: Mutex<Option<Arc<ClientConfig>>>,
    pool: Pool,
    told: Option<Told>,
}

impl SqlServerConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
            tls: Mutex::new(None),
            pool: Pool::default(),
            told: None,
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

    fn tls(&self) -> Result<Arc<ClientConfig>, ConnectError> {
        tls::TLS.cached_config(
            &self.tls,
            &self.settings.extra_roots,
            self.settings.trust_server_certificate,
        )
    }
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// Options of `Sql.Database` that change nothing in the rows bicraft reads (navigation
/// columns, parallelism, failover, cross-database folding, session context).
const IGNORED_OPTIONS: &[&str] = &[
    "CreateNavigationProperties",
    "NavigationPropertyNameGenerator",
    "MaxDegreeOfParallelism",
    "MultiSubnetFailover",
    "UnsafeTypeConversions",
    "EnableCrossDatabaseFolding",
    "ContextInfo",
    "OmitSRGColumns",
];

impl Connector for SqlServerConnector {
    fn name(&self) -> &'static str {
        "sqlserver"
    }

    fn handles(&self, function: &str) -> bool {
        matches!(
            function,
            "Sql.Database"
                | "Sql.Databases"
                | DATAVERSE
                | fabric::WAREHOUSE
                | fabric::LAKEHOUSE
                | fabric::FABRIC_SQL
                | fabric::SQL_ANALYTICS
                | datamarts::FUNCTION
        )
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if function == DATAVERSE {
            return self.open_dataverse(args);
        }
        if matches!(
            function,
            fabric::WAREHOUSE | fabric::LAKEHOUSE | fabric::FABRIC_SQL
        ) {
            return self.open_fabric(function, args);
        }
        if function == fabric::SQL_ANALYTICS {
            return self.open_sql_analytics(args);
        }
        if function == datamarts::FUNCTION {
            return self.open_datamarts(args);
        }
        let text = |i: usize, what: &str| match args.get(i) {
            Some(Arg::Text(t)) => Ok(t.clone()),
            _ => Err(unsupported(format!("{function}: the {what} must be text"))),
        };
        let all = function == "Sql.Databases";
        let server_text = text(0, "server")?;
        let server = server::parse(&server_text).map_err(unsupported)?;
        let database = if all { None } else { Some(text(1, "database")?) };
        if database
            .as_ref()
            .is_some_and(|d| d.trim().is_empty() || d.chars().count() > 128)
        {
            return Err(unsupported(format!(
                "{function}: the database name must be 1 to 128 characters"
            )));
        }
        let at = if all { 1 } else { 2 };
        if args.len() > at + 1 {
            return Err(unsupported(format!(
                "{function} takes at most {} arguments",
                at + 1
            )));
        }
        let mut settings = self.settings.clone();
        let mut query = None;
        let mut hierarchical = false;
        match args.get(at) {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                for (name, v) in fields {
                    match (name.as_str(), v) {
                        ("Query", Arg::Text(q)) if !all => query = Some(q.clone()),
                        ("Query", Arg::Null) => {}
                        ("HierarchicalNavigation", Arg::Logical(b)) => hierarchical = *b,
                        ("HierarchicalNavigation", Arg::Null) => {}
                        ("CommandTimeout", v) => {
                            settings.command_timeout = bicraft_data::wire::duration(function, name, v)?
                        }
                        ("ConnectionTimeout", v) => {
                            settings.connect_timeout = bicraft_data::wire::duration(function, name, v)?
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
        Ok(Box::new(SqlSource {
            server,
            server_text,
            all,
            database,
            query,
            prelude: String::new(),
            fold: false,
            hierarchical,
            dataverse: false,
            settings,
            credentials: Arc::clone(&self.credentials),
            tls: self.tls()?,
            conn: None,
            pool: self.pool.clone(),
            key: None,
            told: self.told.clone(),
            listings: HashMap::new(),
            tables: HashMap::new(),
            keys: HashMap::new(),
        }))
    }
}

/// The M function of Power Query's Dataverse connector.
const DATAVERSE: &str = "CommonDataService.Database";

impl SqlServerConnector {
    /// `CommonDataService.Database(server, options)`: a Dataverse environment's TDS endpoint
    /// (`server` its host, `<org>.crm.dynamics.com`, optionally `,port`), logged in to its
    /// default database. Learn's one option, `CreateNavigationProperties` (relationship columns,
    /// which bicraft does not add), changes nothing; without a server, Desktop lists the
    /// environments through the Power Platform service, which bicraft does not call.
    fn open_dataverse(&self, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let server_text = match args.first() {
            Some(Arg::Text(t)) => t.trim().to_string(),
            None | Some(Arg::Null) => {
                return Err(unsupported(format!(
                    "{DATAVERSE}: give the environment's domain (<org>.crm.dynamics.com); listing \
                     the environments you can reach needs the Power Platform service, which bicraft \
                     does not call"
                )));
            }
            Some(_) => return Err(unsupported(format!("{DATAVERSE}: the server must be text"))),
        };
        if args.len() > 2 {
            return Err(unsupported(format!("{DATAVERSE} takes at most 2 arguments")));
        }
        if server_text.contains("://") || server_text.ends_with('/') {
            return Err(unsupported(format!(
                "{DATAVERSE}: give the environment's domain without https:// or a trailing / \
                 (<org>.crm.dynamics.com)"
            )));
        }
        let server = server::parse(&server_text).map_err(unsupported)?;
        if server.instance.is_some() {
            return Err(unsupported(format!(
                "{DATAVERSE}: a Dataverse environment has no instance name"
            )));
        }
        match args.get(1) {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                for (name, v) in fields {
                    match (name.as_str(), v) {
                        ("CreateNavigationProperties", Arg::Logical(_) | Arg::Null) => {}
                        (n, _) => {
                            return Err(unsupported(format!(
                                "{DATAVERSE}: option `{n}` is not supported by bicraft (it takes \
                                 CreateNavigationProperties, true or false)"
                            )));
                        }
                    }
                }
            }
            Some(_) => return Err(unsupported(format!("{DATAVERSE}: the options must be a record"))),
        }
        Ok(Box::new(SqlSource {
            server,
            server_text,
            all: false,
            database: None,
            query: None,
            prelude: String::new(),
            fold: false,
            hierarchical: false,
            dataverse: true,
            settings: self.settings.clone(),
            credentials: Arc::clone(&self.credentials),
            tls: self.tls()?,
            conn: None,
            pool: self.pool.clone(),
            key: None,
            told: self.told.clone(),
            listings: HashMap::new(),
            tables: HashMap::new(),
            keys: HashMap::new(),
        }))
    }
}

/// A user table or view.
#[derive(Debug, Clone)]
struct Object {
    schema: String,
    item: String,
    view: bool,
}

/// A table's `Name` in the flat navigation table: `schema.item`, the bare item in `dbo`
/// (docs/formats/desktop-connectors.md).
fn flat_name(schema: &str, item: &str) -> String {
    if schema == "dbo" {
        item.to_string()
    } else {
        format!("{schema}.{item}")
    }
}

/// The navigation tree and queries of one connector call.
struct SqlSource {
    server: server::Server,
    server_text: String,
    /// `Sql.Databases`: the first level is the databases.
    all: bool,
    database: Option<String>,
    query: Option<String>,
    /// `DECLARE`s of a native query's parameters, sent before every statement.
    prelude: String,
    /// `Value.NativeQuery` with `EnableFolding = true`: later steps fold over the query.
    fold: bool,
    hierarchical: bool,
    /// `CommonDataService.Database`: Microsoft Entra sign-in only, native queries checked
    /// against Dataverse's SQL, no foreign keys read.
    dataverse: bool,
    settings: Settings,
    credentials: CredentialProvider,
    tls: Arc<ClientConfig>,
    conn: Option<Conn>,
    /// Where `conn` goes when the source is dropped.
    pool: Pool,
    /// `conn`'s key in `pool`; `None`: it does not go back (a native query's).
    key: Option<u64>,
    /// What the server said to the other sources of the question ([`SqlSource::shared`]).
    told: Option<Told>,
    /// Objects of a database (`None`: the login's), listed once.
    listings: HashMap<Option<String>, Vec<Object>>,
    /// Columns of a table by its quoted name.
    tables: HashMap<String, Vec<Column>>,
    /// What the catalog says of a table's keys, by its quoted name.
    keys: HashMap<String, TableKeys>,
}

/// Most navigation entries listed.
const MAX_LISTING: usize = 100_000;

fn entry(name: String, kind: &str, leaf: bool, fields: Vec<(String, String)>) -> NavEntry {
    NavEntry {
        name,
        kind: kind.to_string(),
        leaf,
        fields,
    }
}

fn object_entry(o: &Object, name: String) -> NavEntry {
    entry(
        name,
        if o.view { "View" } else { "Table" },
        true,
        vec![
            ("Schema".into(), o.schema.clone()),
            ("Item".into(), o.item.clone()),
        ],
    )
}

fn text_at(row: &[bicraft_data::connect::RemoteValue], i: usize) -> Option<String> {
    match row.get(i) {
        Some(bicraft_data::connect::RemoteValue::Text(t)) => Some(t.clone()),
        _ => None,
    }
}

impl SqlSource {
    fn connect(&mut self) -> Result<&mut Conn, ConnectError> {
        if self.conn.is_none() {
            let credential = (self.credentials)(&self.server_text)
                .map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?;
            // Dataverse's TDS endpoint takes Microsoft Entra ID only (Learn): a login or a
            // Windows account never leaves bicraft
            if self.dataverse && !matches!(credential, Credential::AccessToken(_)) {
                return Err(ConnectError::new(
                    ConnectErrorKind::Credentials,
                    format!(
                        "Dataverse: `{}` signs in with a Microsoft Entra ID account only, not a SQL \
                         Server or Windows login: sign in to it (Data source settings › Sign in…, \
                         source.sign_in)",
                        self.server_text
                    ),
                ));
            }
            // a native query may change the session: its connection is its own
            let key = self
                .query
                .is_none()
                .then(|| self.pool.0.key(&self.signed_in(&credential)));
            let reused = key.and_then(|k| self.pool.0.take(k));
            self.conn = Some(match reused {
                Some(c) => c,
                None => self.open(&credential)?,
            });
            self.key = key;
        }
        self.conn
            .as_mut()
            .ok_or_else(|| ConnectError::new(ConnectErrorKind::Network, "SQL Server: no connection"))
    }

    /// What this source's connections are kept under in the pool: the server and database, how it logs
    /// in (the kind, the login, the password or the token: another token never gets the
    /// connection) and every setting that stays with the connection.
    fn signed_in(&self, credential: &Credential) -> impl Hash {
        let auth = match credential {
            Credential::Sql { user, password } => ("sql", None, user.as_str(), password.text()),
            Credential::Windows => ("windows", None, "", ""),
            Credential::WindowsAccount {
                domain,
                user,
                password,
            } => (
                "windows account",
                domain.as_deref(),
                user.as_str(),
                password.text(),
            ),
            Credential::AccessToken(token) => ("token", None, "", token.text()),
        };
        let (server, s) = (&self.server, &self.settings);
        (
            (&server.host, server.port, &server.instance, &self.database),
            auth,
            (s.trust_server_certificate, &s.extra_roots),
            (s.command_timeout, s.max_value_bytes),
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
            "sqlserver",
            self.signed_in(&credential),
            (&self.query, &self.prelude, self.dataverse),
        ));
        told.ask(key, what, || ask(self))
    }

    /// Opens a new connection, following one redirect.
    fn open(&self, credential: &Credential) -> Result<Conn, ConnectError> {
        let windows = |spn_host: &str, port: u16| -> Result<sspi::Context, ConnectError> {
            let spn = sspi::spn(spn_host, port);
            match credential {
                Credential::WindowsAccount {
                    domain,
                    user,
                    password,
                } => Ok(sspi::Context::account(
                    &spn,
                    domain.as_deref(),
                    user,
                    password.text(),
                )),
                _ => sspi::Context::current_user(&spn),
            }
        };
        let port = match (self.server.port, &self.server.instance) {
            (Some(p), _) => p,
            (None, Some(i)) => server::instance_port(&self.server.host, i, self.settings.browser_timeout)
                .map_err(|e| ConnectError::new(ConnectErrorKind::Network, e))?,
            (None, None) => server::DEFAULT_PORT,
        };
        let database = self.database.clone().unwrap_or_default();
        let mut host = self.server.host.clone();
        let mut port = port;
        let mut opened = None;
        for _ in 0..2 {
            let target = conn::Target {
                host: &host,
                port,
                auth: match credential {
                    Credential::Sql { user, password } => conn::Auth::Sql {
                        user,
                        password: password.text(),
                    },
                    Credential::AccessToken(token) => conn::Auth::Token(token.text()),
                    Credential::Windows | Credential::WindowsAccount { .. } => conn::Auth::Windows(&windows),
                },
                database: &database,
                tls: Arc::clone(&self.tls),
                connect_timeout: self.settings.connect_timeout,
                command_timeout: self.settings.command_timeout,
                max_value: self.settings.max_value_bytes,
            };
            match conn::open(&target)? {
                Opened::Conn(c) => {
                    opened = Some(*c);
                    break;
                }
                Opened::Routed { host: h, port: p } => {
                    host = server::parse(&h)
                        .map_err(|e| ConnectError::new(ConnectErrorKind::Network, e))?
                        .host;
                    port = p;
                }
            }
        }
        opened.ok_or_else(|| {
            ConnectError::new(
                ConnectErrorKind::Network,
                "SQL Server: the server redirected the login twice",
            )
        })
    }

    /// Runs `sql`; a failure drops the connection.
    fn run(&mut self, sql: &str, max_rows: usize) -> Result<ResultSet, ConnectError> {
        let batch;
        let sql = if self.prelude.is_empty() {
            sql
        } else {
            batch = format!("{}{sql}", self.prelude);
            &batch
        };
        let r = self.connect()?.query(sql, max_rows);
        if r.is_err() {
            // (it may be in the middle of an answer)
            self.conn = None;
        }
        r
    }

    /// [`SqlSource::run`], the rows handed to `out` as they arrive.
    fn run_columns(
        &mut self,
        sql: &str,
        max_rows: usize,
        out: &mut ColumnChunks<'_>,
    ) -> Result<(), ConnectError> {
        let sql = format!("{}{sql}", self.prelude);
        let read = self.connect()?.query_columns(&sql, max_rows, out);
        if read.is_err() {
            // (it may be in the middle of an answer)
            self.conn = None;
        }
        out.finish(read?)
    }

    /// The database a path is in (`Sql.Databases`: its first name) and the rest of the path.
    fn split<'p>(&self, path: &'p [String]) -> Result<(Option<String>, &'p [String]), ConnectError> {
        if self.all {
            match path.split_first() {
                Some((db, rest)) => Ok((Some(db.clone()), rest)),
                None => Err(unsupported("Sql.Databases: name a database first")),
            }
        } else {
            Ok((None, path))
        }
    }

    fn objects(&mut self, db: Option<String>) -> Result<Vec<Object>, ConnectError> {
        if let Some(l) = self.listings.get(&db) {
            return Ok(l.clone());
        }
        let list = self.shared(&format!("tables of {db:?}"), |s| s.list_objects(db.as_deref()))?;
        self.listings.insert(db, list.clone());
        Ok(list)
    }

    fn list_objects(&mut self, db: Option<&str>) -> Result<Vec<Object>, ConnectError> {
        let r = self.run(&sql::objects(db), MAX_LISTING)?;
        Ok(r.rows
            .iter()
            .filter_map(|row| {
                Some(Object {
                    schema: text_at(row, 0)?,
                    item: text_at(row, 1)?,
                    view: text_at(row, 2)?.trim().eq_ignore_ascii_case("V"),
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
        let (db, rest) = self.split(path)?;
        let (schema, item) = match (self.hierarchical, rest) {
            (true, [schema, item]) => (schema.clone(), item.clone()),
            (false, [name]) => {
                let list = self.objects(db.clone())?;
                let o = list
                    .iter()
                    .find(|o| flat_name(&o.schema, &o.item) == *name)
                    .ok_or_else(|| {
                        ConnectError::new(
                            ConnectErrorKind::DataSource,
                            format!("Microsoft SQL: no table or view `{name}`"),
                        )
                    })?;
                (o.schema.clone(), o.item.clone())
            }
            _ => return Err(unsupported("this SQL Server navigation path is not a table")),
        };
        Ok(match db {
            Some(d) => sql::path(&[&d, &schema, &item]),
            None => sql::path(&[&schema, &item]),
        })
    }

    /// The statement of a folded query, with the tables it joins.
    fn select(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        self.select_columns(q).map(|(text, _)| text)
    }

    /// The statement of a folded query, and the columns of its rows, which another may read
    /// ([`RemoteQuery::rows`], [`RemoteQuery::join_rows`]).
    fn select_columns(&mut self, q: &RemoteQuery) -> Result<(String, Vec<Column>), ConnectError> {
        let failed = |e: String| ConnectError::new(ConnectErrorKind::DataSource, e);
        let (mut name, mut cols) = match &q.rows {
            Some(r) => {
                let (text, columns) = self.select_columns(&r.query)?;
                sql::rows(&text, &columns, r.change.as_ref()).map_err(failed)?
            }
            None => {
                let name = self.table(&q.table)?;
                let cols = self.table_columns(&name)?;
                (name, cols)
            }
        };
        // a union: its branches' columns, in their order
        if let Some(first) = q.union.first() {
            cols = first
                .columns
                .iter()
                .filter_map(|n| cols.iter().find(|c| c.name == *n).cloned())
                .collect();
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
        let text = sql::select_joined(q, &name, &cols, &joined).map_err(failed)?;
        let columns = sql::output(q, &cols, &joined).map_err(failed)?;
        Ok((text, columns))
    }

    /// Whether the server speaks the whole of T-SQL: not Dataverse's endpoint, nor the warehouses of
    /// Synapse, Fabric and a datamart, on which nothing more than one `SELECT` over tables was tried.
    fn whole_sql(&self) -> bool {
        let host = self.server.host.as_str();
        !self.dataverse && !server::is_fabric(host) && !server::is_synapse(host) && !server::is_datamart(host)
    }

    fn table_columns(&mut self, name: &str) -> Result<Vec<Column>, ConnectError> {
        if let Some(c) = self.tables.get(name) {
            return Ok(c.clone());
        }
        let columns = self.shared(&format!("columns of {name}"), |s| {
            s.run(&sql::columns(name), 0).map(|r| r.columns)
        })?;
        self.tables.insert(name.to_string(), columns.clone());
        Ok(columns)
    }
}

impl Drop for SqlSource {
    /// The connection goes back to the pool when it waits for a batch.
    fn drop(&mut self) {
        self.pool.0.give_back(self.key, self.conn.take());
    }
}

fn remote_columns(cols: &[Column]) -> Result<Vec<RemoteColumn>, ConnectError> {
    cols.iter().map(sql::remote_column).collect()
}

fn rows(r: ResultSet) -> Result<RemoteRows, ConnectError> {
    Ok(RemoteRows {
        columns: remote_columns(&r.columns)?,
        rows: r.rows,
    })
}

impl Source for SqlSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        // a database of Sql.Databases needs no listing; anything else is found in the listing
        Ok(match (self.all, path, kind) {
            (true, [], None | Some("Database")) => {
                Some(entry(name.to_string(), "Database", false, Vec::new()))
            }
            _ => None,
        })
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if self.all && path.is_empty() {
            let r = self.run(sql::databases(), MAX_LISTING)?;
            return Ok(r
                .rows
                .iter()
                .filter_map(|row| text_at(row, 0))
                .map(|n| entry(n, "Database", false, Vec::new()))
                .collect());
        }
        let (db, rest) = self.split(path)?;
        let objects = self.objects(db)?;
        Ok(match (self.hierarchical, rest) {
            (false, []) => objects
                .iter()
                .map(|o| object_entry(o, flat_name(&o.schema, &o.item)))
                .collect(),
            (true, []) => {
                let mut schemas: Vec<String> = objects.iter().map(|o| o.schema.clone()).collect();
                schemas.dedup();
                schemas
                    .into_iter()
                    .map(|s| entry(s, "Schema", false, Vec::new()))
                    .collect()
            }
            (true, [schema]) => objects
                .iter()
                .filter(|o| o.schema == *schema)
                .map(|o| object_entry(o, o.item.clone()))
                .collect(),
            _ => return Err(unsupported("this SQL Server navigation path has no children")),
        })
    }

    fn may_hold_binary(&self) -> bool {
        true
    }

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        match (self.hierarchical, self.split(path)) {
            (false, Ok((_, []))) | (true, Ok((_, [_]))) => &["Schema", "Item"],
            _ => &[],
        }
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let name = self.table(path)?;
        let cols = self.table_columns(&name)?;
        remote_columns(&cols)
    }

    fn whole_decimals(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let name = self.table(path)?;
        let columns = self.table_columns(&name)?;
        let whole = columns.into_iter().filter(|c| c.ty.is_whole_decimal());
        Ok(whole.map(|c| c.name).collect())
    }

    fn cents(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let name = self.table(path)?;
        let columns = self.table_columns(&name)?;
        let cents = columns.into_iter().filter(|c| c.ty.is_cents());
        Ok(cents.map(|c| c.name).collect())
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if q.table.is_empty() && !(self.fold && !NativeQuery::plain(q)) {
            let Some(native) = self.query.clone() else {
                return Err(unsupported("a SQL Server navigation table has no rows"));
            };
            return rows(self.run(&native, max_rows)?);
        }
        let text = self.select(q)?;
        rows(self.run(&text, max_rows)?)
    }

    fn fetch_columns(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        out: &mut ColumnChunks<'_>,
    ) -> Result<(), ConnectError> {
        let text = match &self.query {
            Some(native) if q.table.is_empty() && !(self.fold && !NativeQuery::plain(q)) => native.clone(),
            None if q.table.is_empty() => {
                return Err(unsupported("a SQL Server navigation table has no rows"));
            }
            _ => self.select(q)?,
        };
        self.run_columns(&text, max_rows, out)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let text = if q.table.is_empty() && !(self.fold && !NativeQuery::plain(q)) {
            match self.query.clone() {
                Some(t) => t,
                None => return Ok(None),
            }
        } else {
            self.select(q)?
        };
        Ok(Some(format!("{}{text}", self.prelude)))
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

    /// `BIN` / `BIN2` collations order by code point or code unit (Unicode data) or by byte
    /// (code-page data), padding with spaces.
    fn folds_text_order(&self) -> bool {
        true
    }

    fn folds_join(&self) -> bool {
        self.query.is_none()
    }

    fn folds_having(&self) -> bool {
        self.whole_sql()
    }

    fn folds_rows(&self) -> Option<RowsFolding> {
        (self.query.is_none() && self.whole_sql()).then_some(RowsFolding {
            full_join: true,
            average: true,
            ..RowsFolding::default()
        })
    }

    fn folds_fill(&mut self) -> Result<bool, ConnectError> {
        Ok(true)
    }

    fn table_keys(&mut self, path: &[String]) -> Result<TableKeys, ConnectError> {
        let name = self.table(path)?;
        if let Some(k) = self.keys.get(&name) {
            return Ok(k.clone());
        }
        let (db, _) = self.split(path)?;
        let hierarchical = self.hierarchical;
        let list = self.objects(db.clone())?;
        let (_, rest) = self.split(path)?;
        let at = list.iter().find(|o| match rest {
            [item] => !hierarchical && flat_name(&o.schema, &o.item) == *item,
            [schema, item] => hierarchical && o.schema == *schema && o.item == *item,
            _ => false,
        });
        let Some(o) = at else {
            return Ok(TableKeys::default());
        };
        let text = sql::table_keys(db.as_deref(), &o.schema, &o.item);
        let keys = match self.run(&text, MAX_LISTING) {
            Ok(r) => TableKeys::from_rows(&r.rows),
            Err(e) if e.kind == ConnectErrorKind::DataSource => TableKeys::default(),
            Err(e) => return Err(e),
        };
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

    /// The foreign keys of each database the tables at `tables` are in, from `sys.foreign_keys`
    /// and `sys.foreign_key_columns` (the evaluator keeps those among `tables`); the tables get
    /// their navigation paths (the flat `Name`, or the schema then the item with hierarchical
    /// navigation, after the database for `Sql.Databases`).
    fn foreign_keys(&mut self, tables: &[Vec<String>]) -> Result<Option<Vec<ForeignKey>>, ConnectError> {
        // Dataverse's SQL reads no catalog of keys (its metadata functions are refused)
        if self.dataverse {
            return Ok(None);
        }
        let mut databases: Vec<Option<String>> = Vec::new();
        for path in tables {
            let (db, _) = self.split(path)?;
            if !databases.contains(&db) {
                databases.push(db);
            }
        }
        let mut out = Vec::new();
        for db in databases {
            let r = self.run(&sql::foreign_keys(db.as_deref()), MAX_LISTING)?;
            let hierarchical = self.hierarchical;
            out.extend(ForeignKey::from_rows(&r.rows, |schema, item| {
                let mut path: Vec<String> = db.iter().cloned().collect();
                if hierarchical {
                    path.extend([schema.to_string(), item.to_string()]);
                } else {
                    path.push(flat_name(schema, item));
                }
                path
            }));
        }
        Ok(Some(out))
    }

    /// A database's node (`Sql.Database`'s root, or a database of `Sql.Databases`) runs the
    /// query in that database, its record parameters declared before it.
    fn native_query(
        &mut self,
        path: &[String],
        native: &NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        let database = match (self.all, path) {
            (false, []) if self.query.is_none() => self.database.clone(),
            (true, [db]) => Some(db.clone()),
            _ => {
                return Err(unsupported(
                    "Value.NativeQuery: give a SQL Server database (Sql.Database, or a database of Sql.Databases)",
                ));
            }
        };
        if native.query.trim().is_empty() {
            return Err(unsupported("Value.NativeQuery: the query is empty"));
        }
        if self.dataverse
            && let Some(why) = sql::dataverse_refusal(&native.query)
        {
            return Err(unsupported(format!("Value.NativeQuery on Dataverse: {why}")));
        }
        let prelude = sql::declares(&native.named("SQL Server")?).map_err(unsupported)?;
        Ok(Some(Box::new(SqlSource {
            server: self.server.clone(),
            server_text: self.server_text.clone(),
            all: false,
            database,
            query: Some(native.query.clone()),
            prelude,
            fold: native.fold,
            hierarchical: false,
            dataverse: self.dataverse,
            settings: self.settings.clone(),
            credentials: Arc::clone(&self.credentials),
            tls: Arc::clone(&self.tls),
            conn: None,
            pool: self.pool.clone(),
            key: None,
            told: self.told.clone(),
            listings: HashMap::new(),
            tables: HashMap::new(),
            keys: HashMap::new(),
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_queries_run_in_a_database_with_their_parameters_declared() {
        let c = SqlServerConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let mut all = c.open("Sql.Databases", &[Arg::Text("srv".into())]).unwrap();
        let params = Arg::Record(vec![
            ("id".into(), Arg::Number(5.0)),
            ("name".into(), Arg::Text("O'Brien".into())),
            ("ok".into(), Arg::Logical(true)),
            ("rate".into(), Arg::Number(0.5)),
            ("none".into(), Arg::Null),
        ]);
        let q = |parameters: Arg, fold: bool| NativeQuery {
            query: "select * from t where id = @id".into(),
            parameters,
            fold,
        };
        let mut native = all
            .native_query(&["db".into()], &q(params, true))
            .unwrap()
            .unwrap();
        assert!(native.root_is_table() && native.root_folds());
        assert_eq!(
            native.native(&RemoteQuery::default()).unwrap().unwrap(),
            "DECLARE @id bigint = 5;\nDECLARE @name nvarchar(max) = N'O''Brien';\nDECLARE @ok bit = 1;\n\
             DECLARE @rate float = 5e-1;\nDECLARE @none sql_variant = NULL;\nselect * from t where id = @id"
        );
        let at = Arg::DateTime {
            year: 2026,
            month: 2,
            day: 1,
            millis: 36_000_005,
            offset_minutes: Some(-330),
        };
        let dated = Arg::Record(vec![("at".into(), at), ("t".into(), Arg::Time(29_100_000))]);
        let mut native = all
            .native_query(&["db".into()], &q(dated, false))
            .unwrap()
            .unwrap();
        let sent = native.native(&RemoteQuery::default()).unwrap().unwrap();
        assert!(
            sent.starts_with(
                "DECLARE @at datetimeoffset(3) = '2026-02-01T10:00:00.005-05:30';\n\
                 DECLARE @t time(3) = '08:05:00.000';\n"
            ),
            "{sent}"
        );
        // the server's node, a list of parameters, an irregular or repeated name are refused
        assert!(all.native_query(&[], &q(Arg::Null, false)).is_err());
        assert!(
            all.native_query(&["db".into()], &q(Arg::List(vec![Arg::Number(1.0)]), false))
                .is_err()
        );
        for name in ["a b", "1a", "x;--"] {
            let p = Arg::Record(vec![(name.into(), Arg::Number(1.0))]);
            assert!(all.native_query(&["db".into()], &q(p, false)).is_err(), "{name}");
        }
        let twice = Arg::Record(vec![("a".into(), Arg::Null), ("A".into(), Arg::Null)]);
        assert!(all.native_query(&["db".into()], &q(twice, false)).is_err());
        // a database's own node, without folding
        let mut one = c
            .open("Sql.Database", &[Arg::Text("srv".into()), Arg::Text("db".into())])
            .unwrap();
        let plain = one.native_query(&[], &q(Arg::Null, false)).unwrap().unwrap();
        assert!(plain.root_is_table() && !plain.root_folds());
        assert!(sql::derived("select 1 -- c").ends_with("-- c\n) AS [_]"));
    }

    #[test]
    fn options_are_checked() {
        let c = SqlServerConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let open = |args: Vec<Arg>| c.open("Sql.Database", &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        assert!(open(vec![t("srv"), t("db")]).is_ok());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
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
        assert!(open(vec![t("srv"), t("")]).is_err());
        assert!(open(vec![t("a b"), t("db")]).is_err());
        assert!(open(vec![t("srv")]).is_err());
        assert!(
            c.open("Sql.Databases", &[t("srv"), rec(vec![("Query", t("x"))])])
                .is_err()
        );
        assert!(c.open("Sql.Databases", &[t("srv")]).is_ok());
        assert_eq!(format!("{:?}", Password::new("secret")), "Password(***)");
    }
}
