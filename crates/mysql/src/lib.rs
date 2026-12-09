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
//! - MySQL types mapped to M types ([`types`]); server errors become catchable
//!   `DataSource.Error`s ("MySQL: 1146 (42S02): …"), a refused sign-in a credentials error.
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
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bicraft_data::connect::{
    Arg, Chunks, ColumnChunks, ConnectError, ConnectErrorKind, Connector, NavEntry, RemoteColumn,
    RemoteQuery, RemoteRows, RemoteValue, Source,
};
use rustls::ClientConfig;

use crate::conn::{Conn, ResultSet};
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

fn flag(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Some(true),
        "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

impl Settings {
    /// The defaults with `BICRAFT_MYSQL_CA_FILE` (a PEM file of CA certificates),
    /// `BICRAFT_MYSQL_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and `BICRAFT_MYSQL_ENCRYPT`
    /// (`0`/`false`: no TLS) applied.
    pub fn from_env() -> Result<Self, String> {
        let mut s = Self::default();
        if let Ok(v) = bicraft_env::var(TRUST_ENV) {
            s.trust_server_certificate = flag(&v).unwrap_or(false);
        }
        if let Ok(v) = bicraft_env::var(ENCRYPT_ENV) {
            s.encrypt = flag(&v).ok_or_else(|| format!("{ENCRYPT_ENV}: expected 1 or 0"))?;
        }
        if let Some(path) = bicraft_env::var_os(CA_FILE_ENV).filter(|p| !p.is_empty()) {
            let text = std::fs::read(&path).map_err(|e| format!("{CA_FILE_ENV}: {e}"))?;
            s.extra_roots = tls::pem_certificates(&text).map_err(|e| format!("{CA_FILE_ENV}: {e}"))?;
        }
        Ok(s)
    }
}

/// The MySQL connector ([`Connector`] named `mysql`).
pub struct MySqlConnector {
    credentials: CredentialProvider,
    settings: Settings,
    tls: Mutex<Option<Arc<ClientConfig>>>,
    pool: Pool,
}

impl MySqlConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
            tls: Mutex::new(None),
            pool: Pool::default(),
        }
    }

    /// The connector keeping its idle connections in `pool` (shared with the session's other
    /// connectors) instead of a pool of its own.
    #[must_use]
    pub fn with_pool(mut self, pool: Pool) -> Self {
        self.pool = pool;
        self
    }

    fn tls(&self) -> Result<Option<Arc<ClientConfig>>, ConnectError> {
        if !self.settings.encrypt {
            return Ok(None);
        }
        let mut slot = match self.tls.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        };
        if let Some(c) = slot.as_ref() {
            return Ok(Some(Arc::clone(c)));
        }
        let c = tls::config(&self.settings.extra_roots, self.settings.trust_server_certificate)?;
        *slot = Some(Arc::clone(&c));
        Ok(Some(c))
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

/// A duration option, bounded to 1 s – 24 h.
fn duration(name: &str, v: &Arg) -> Result<Duration, ConnectError> {
    match v {
        Arg::Duration(ms) if *ms >= 1000 && *ms <= 86_400_000 => Ok(Duration::from_millis(ms.unsigned_abs())),
        Arg::Duration(_) => Err(unsupported(format!(
            "{FUNCTION}: {name} must be between 1 second and 24 hours"
        ))),
        _ => Err(unsupported(format!("{FUNCTION}: {name} must be a duration"))),
    }
}

fn logical(name: &str, v: &Arg) -> Result<Option<bool>, ConnectError> {
    match v {
        Arg::Null => Ok(None),
        Arg::Logical(b) => Ok(Some(*b)),
        _ => Err(unsupported(format!("{FUNCTION}: {name} must be a logical value"))),
    }
}

impl Connector for MySqlConnector {
    fn name(&self) -> &'static str {
        "mysql"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let text = |i: usize, what: &str| match args.get(i) {
            Some(Arg::Text(t)) => Ok(t.clone()),
            _ => Err(unsupported(format!("{function}: the {what} must be text"))),
        };
        let server_text = text(0, "server")?;
        let server = server::parse(&server_text).map_err(unsupported)?;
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
                        ("CommandTimeout", v) => settings.command_timeout = duration(name, v)?,
                        ("ConnectionTimeout", v) => settings.connect_timeout = duration(name, v)?,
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
            read,
            single,
            settings,
            credentials: Arc::clone(&self.credentials),
            tls: self.tls()?,
            conn: None,
            pool: self.pool.clone(),
            key: None,
            listing: None,
            tables: HashMap::new(),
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
    listing: Option<Vec<Object>>,
    /// Columns of a table by its quoted name.
    tables: HashMap<String, Vec<RemoteColumn>>,
}

/// Most navigation entries listed.
const MAX_LISTING: usize = 100_000;

fn text_at(row: &[RemoteValue], i: usize) -> Option<String> {
    match row.get(i) {
        Some(RemoteValue::Text(t)) => Some(t.clone()),
        _ => None,
    }
}

impl MySqlSource {
    fn connect(&mut self) -> Result<&mut Conn, ConnectError> {
        if self.conn.is_none() {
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
                max_packet: self.settings.max_packet_bytes,
                max_value: self.settings.max_value_bytes,
            };
            // a native query may change the session: its connection is its own
            let key = self.query.is_none().then(|| {
                let s = &self.settings;
                self.pool.0.key(&(
                    (
                        target.host,
                        target.port,
                        target.database,
                        target.user,
                        target.password,
                    ),
                    (target.tls.is_some(), s.trust_server_certificate, &s.extra_roots),
                    (target.command_timeout, target.max_packet, target.max_value),
                ))
            });
            let reused = key.and_then(|k| self.pool.0.take(k));
            self.conn = Some(match reused {
                Some(c) => c,
                None => conn::open(&target)?,
            });
            self.key = key;
        }
        self.conn
            .as_mut()
            .ok_or_else(|| ConnectError::new(ConnectErrorKind::Network, "MySQL: no connection"))
    }

    /// Runs `sql` on the connection; a failure other than a server error drops it.
    fn run(&mut self, sql: &str, max_rows: usize) -> Result<ResultSet, ConnectError> {
        let read = self.read;
        let r = self.connect()?.query(sql, max_rows, read);
        if let Err(e) = &r
            && e.kind != ConnectErrorKind::DataSource
        {
            self.conn = None;
        }
        r
    }

    fn objects(&mut self) -> Result<Vec<Object>, ConnectError> {
        if let Some(l) = &self.listing {
            return Ok(l.clone());
        }
        let text = if self.single {
            sql::OBJECTS_ONE
        } else {
            sql::OBJECTS
        };
        let r = self.run(text, MAX_LISTING)?;
        let list: Vec<Object> = r
            .rows
            .iter()
            .filter_map(|row| {
                Some(Object {
                    schema: text_at(row, 0)?,
                    item: text_at(row, 1)?,
                    view: text_at(row, 2)?.eq_ignore_ascii_case("VIEW"),
                })
            })
            .collect();
        self.listing = Some(list.clone());
        Ok(list)
    }

    /// The quoted name of the table at `path`.
    fn table(&mut self, path: &[String]) -> Result<String, ConnectError> {
        let [name] = path else {
            return Err(unsupported("this MySQL navigation path is not a table"));
        };
        let list = self.objects()?;
        let o = list
            .iter()
            .find(|o| format!("{}.{}", o.schema, o.item) == *name)
            .ok_or_else(|| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("MySQL: no table or view `{name}`"),
                )
            })?;
        Ok(sql::path(&[&o.schema, &o.item]))
    }

    fn table_columns(&mut self, name: &str) -> Result<Vec<RemoteColumn>, ConnectError> {
        if let Some(c) = self.tables.get(name) {
            return Ok(c.clone());
        }
        let cols = self.run(&sql::columns(name), 0)?.columns;
        self.tables.insert(name.to_string(), cols.clone());
        Ok(cols)
    }

    /// The statement that reads `q`'s rows: the native query, or the folded one.
    fn statement(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        if q.table.is_empty() {
            return self
                .query
                .clone()
                .ok_or_else(|| unsupported("a MySQL navigation table has no rows"));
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
        sql::select(q, &name, &cols, &joined).map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))
    }
}

impl Drop for MySqlSource {
    /// The connection goes back to the pool when it waits for a statement.
    fn drop(&mut self) {
        if let (Some(conn), Some(key)) = (self.conn.take(), self.key)
            && !std::thread::panicking()
        {
            self.pool.0.put(key, conn);
        }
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

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let name = self.table(path)?;
        self.table_columns(&name)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if q.table.is_empty() {
            let Some(native) = self.query.clone() else {
                return Err(unsupported("a MySQL navigation table has no rows"));
            };
            return self.run(&native, max_rows).map(rows);
        }
        let text = self.select(q)?;
        self.run(&text, max_rows).map(rows)
    }

    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let text = self.statement(q)?;
        let read = self.read;
        let mut chunks = Chunks::new(chunk);
        let r = self
            .connect()?
            .query_each(&text, max_rows, read, &mut |cols, row| chunks.row(cols, row));
        if chunks.failed() || r.as_ref().is_err_and(|e| e.kind != ConnectErrorKind::DataSource) {
            // a failure other than a server error, or stopped in the middle of an answer: the
            // connection is not reused
            self.conn = None;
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
        let read = self.read;
        let r = self.connect()?.query_columns(&text, max_rows, read, out);
        if out.failed() || r.as_ref().is_err_and(|e| e.kind != ConnectErrorKind::DataSource) {
            // a failure other than a server error, or stopped in the middle of an answer: the
            // connection is not reused
            self.conn = None;
        }
        out.finish(r?)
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

    fn folds_group(&self) -> bool {
        true
    }

    fn folds_products(&self) -> bool {
        true
    }

    fn folds_join(&self) -> bool {
        true
    }

    fn root_is_table(&self) -> bool {
        self.query.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(c.handles("MySQL.Database") && !c.handles("PostgreSQL.Database"));
        assert_eq!(format!("{:?}", Password::new("secret")), "Password(***)");
    }
}
