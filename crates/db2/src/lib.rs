//! L3: the IBM Db2 connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["db2"]`), it runs the M function Power BI Desktop writes for
//! IBM Db2, `DB2.Database(server, database, options)`, over DRDA (The Open Group's Distributed
//! Relational Database Architecture; [`ddm`], [`types`]) on a TLS connection ([`tls`]), signing in
//! with a user id and a password:
//!
//! - navigation: the tables and views of the database's catalog outside the system schemas
//!   (`Name` `schema.item`, `Schema`, `Item`, `Kind` `Table`/`View`), read from the catalog of
//!   the server's platform (Linux, UNIX and Windows, z/OS, i);
//! - the folded query of a table ([`bicraft_data::connect::RemoteQuery`]: columns, row filter,
//!   sort, row limit, grouping, left joins) as one `SELECT` ([`sql`]); `[Query = "…"]` runs the
//!   native statement as given, and nothing folds into it;
//! - Db2's types mapped to M types ([`types`]); SQL errors become catchable
//!   `DataSource.Error`s ("Db2: SQLCODE -204, SQLSTATE 42704: …"), a refused sign-in a
//!   credentials error.
//!
//! Network access goes only to the server the query names. The credentials come from a
//! [`CredentialProvider`] the caller supplies, asked when the first connection opens; they are
//! never logged, displayed or written. No real Db2 server has been reached yet: the protocol is
//! implemented from its public specification and tested against the fake server of [`fake`].
//! See `docs/formats/db2.md`.
//!
//! The same client runs IBM Informix's `Informix.Database(server, database, options)`
//! ([`Db2Connector::informix`], the connector `informix`): Informix answers DRDA clients on its
//! DRDA listener, so only the SQL differs ([`sql::Flavor::Informix`]: `systables` for navigation,
//! `SELECT FIRST n`, `MDY` dates) and the options are Informix's. No real Informix server has
//! been reached either.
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

pub mod ccsid;
mod conn;
pub mod ddm;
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
    Arg, Chunks, ConnectError, ConnectErrorKind, Connector, NavEntry, RemoteColumn, RemoteQuery, RemoteRows,
    RemoteType, RemoteValue, Source,
};
use bicraft_data::told::{Asks, Told};
use rustls::ClientConfig;

use crate::conn::{Conn, ResultSet};
pub use crate::conn::{PACKAGE, PRDID};

/// The environment variables the engine's default credential provider and [`Settings::from_env`]
/// read.
pub const USER_ENV: &str = "BICRAFT_DB2_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_DB2_PASSWORD";
pub const CA_FILE_ENV: &str = "BICRAFT_DB2_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_DB2_TRUST_SERVER_CERTIFICATE";
/// The Informix connector's credentials (its TLS settings are the DRDA client's, above).
pub const INFORMIX_USER_ENV: &str = "BICRAFT_INFORMIX_USER";
pub const INFORMIX_PASSWORD_ENV: &str = "BICRAFT_INFORMIX_PASSWORD";

/// The M function this connector runs.
pub const FUNCTION: &str = "DB2.Database";

/// The M function of IBM Informix, run by [`Db2Connector::informix`].
pub const INFORMIX_FUNCTION: &str = "Informix.Database";

pub use crate::sql::Flavor;

/// The package collection of Db2's dynamic SQL packages, `PackageCollection`'s default.
pub const DEFAULT_COLLECTION: &str = "NULLID";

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

/// A Db2 user id and its password.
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
    /// Accept any server certificate (still encrypted, but not authenticated).
    pub trust_server_certificate: bool,
    /// More trusted CA certificates (DER), beside the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest single value read (bytes).
    pub max_value_bytes: usize,
    /// Largest reply read (bytes): the query blocks of one answer.
    pub max_reply_bytes: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            command_timeout: Duration::from_secs(10 * 60),
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            max_value_bytes: 256 << 20,
            max_reply_bytes: 512 << 20,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_DB2_CA_FILE` (a PEM file of CA certificates) and
    /// `BICRAFT_DB2_TRUST_SERVER_CERTIFICATE` (`1`/`true`) applied.
    pub fn from_env() -> Result<Self, String> {
        let mut s = Self::default();
        if let Ok(v) = bicraft_env::var(TRUST_ENV) {
            s.trust_server_certificate = bicraft_data::wire::flag(&v).unwrap_or(false);
        }
        if let Some(path) = bicraft_env::var_os(CA_FILE_ENV).filter(|p| !p.is_empty()) {
            let text = std::fs::read(&path).map_err(|e| format!("{CA_FILE_ENV}: {e}"))?;
            s.extra_roots = tls::pem_certificates(&text).map_err(|e| format!("{CA_FILE_ENV}: {e}"))?;
        }
        Ok(s)
    }
}

/// The Db2 connector ([`Connector`] named `db2`), or Informix's (named `informix`).
pub struct Db2Connector {
    flavor: Flavor,
    credentials: CredentialProvider,
    settings: Settings,
    tls: Mutex<Option<Arc<ClientConfig>>>,
    told: Option<Told>,
}

impl Db2Connector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            flavor: Flavor::Db2,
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

    /// The IBM Informix connector: `Informix.Database` over the same DRDA client.
    pub fn informix(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            flavor: Flavor::Informix,
            ..Self::new(credentials, settings)
        }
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

/// Options of `DB2.Database` that change nothing in the rows bicraft reads (navigation columns
/// of relationships, and which client library Desktop uses: bicraft is its own).
const IGNORED_OPTIONS: &[&str] = &["CreateNavigationProperties", "NavigationPropertyNameGenerator"];

fn logical(function: &str, name: &str, v: &Arg) -> Result<Option<bool>, ConnectError> {
    match v {
        Arg::Null => Ok(None),
        Arg::Logical(b) => Ok(Some(*b)),
        _ => Err(unsupported(format!("{function}: {name} must be a logical value"))),
    }
}

/// A name Db2 takes as a database or package collection: 1 to 18 characters, letters, digits,
/// `_`, `@`, `#` and `$`.
fn db2_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 18
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '@' | '#' | '$'))
}

/// A name Informix takes as a database: a letter or `_`, then letters, digits, `_` or `$`, at
/// most 18 bytes (the longest `RDBNAM` the client sends).
fn informix_name(text: &str) -> bool {
    let mut chars = text.chars();
    text.len() <= 18
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
}

/// The options of `Informix.Database` (Microsoft Learn's M reference), checked as Db2's are.
fn informix_options(
    fields: &[(String, Arg)],
    settings: &mut Settings,
) -> Result<Option<String>, ConnectError> {
    let function = INFORMIX_FUNCTION;
    let mut query = None;
    for (name, v) in fields {
        match (name.as_str(), v) {
            ("Query", Arg::Text(q)) => query = Some(q.clone()),
            ("Query", Arg::Null) => {}
            ("CommandTimeout", v) => {
                settings.command_timeout = bicraft_data::wire::duration(function, name, v)?
            }
            ("ConnectionTimeout", v) => {
                settings.connect_timeout = bicraft_data::wire::duration(function, name, v)?
            }
            ("HierarchicalNavigation", v) => {
                if logical(function, name, v)? == Some(true) {
                    return Err(unsupported(format!(
                        "{function}: option `{name} = true` is not supported by bicraft"
                    )));
                }
            }
            (n, _) if IGNORED_OPTIONS.contains(&n) => {}
            (n, _) => {
                return Err(unsupported(format!(
                    "{function}: option `{n}` is not supported by bicraft"
                )));
            }
        }
    }
    Ok(query)
}

impl Connector for Db2Connector {
    fn name(&self) -> &'static str {
        match self.flavor {
            Flavor::Db2 => "db2",
            Flavor::Informix => "informix",
        }
    }

    fn handles(&self, function: &str) -> bool {
        function
            == match self.flavor {
                Flavor::Db2 => FUNCTION,
                Flavor::Informix => INFORMIX_FUNCTION,
            }
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let text = |i: usize, what: &str| match args.get(i) {
            Some(Arg::Text(t)) => Ok(t.clone()),
            _ => Err(unsupported(format!("{function}: the {what} must be text"))),
        };
        let server_text = text(0, "server")?;
        let informix = self.flavor == Flavor::Informix;
        let server = if informix {
            server::parse_informix(&server_text)
        } else {
            server::parse(&server_text)
        }
        .map_err(unsupported)?;
        let database = text(1, "database")?.trim().to_string();
        if informix && !informix_name(&database) {
            return Err(unsupported(format!(
                "{function}: the database name must be 1 to 18 letters, digits, _ or $, starting with a letter or _"
            )));
        }
        if !informix && !db2_name(&database) {
            return Err(unsupported(format!(
                "{function}: the database name must be 1 to 18 letters, digits, _, @, # or $"
            )));
        }
        if args.len() > 3 {
            return Err(unsupported(format!("{function} takes at most 3 arguments")));
        }
        let mut settings = self.settings.clone();
        let mut query = None;
        let mut collection = DEFAULT_COLLECTION.to_string();
        match args.get(2) {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) if informix => query = informix_options(fields, &mut settings)?,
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
                        ("PackageCollection", Arg::Null) => {}
                        ("PackageCollection", Arg::Text(t)) if db2_name(t.trim()) => {
                            collection = t.trim().to_ascii_uppercase();
                        }
                        ("PackageCollection", _) => {
                            return Err(unsupported(format!(
                                "{function}: PackageCollection must be a collection name of 1 to 18 letters, digits, _, @, # or $"
                            )));
                        }
                        ("Implementation", Arg::Null) => {}
                        ("Implementation", Arg::Text(t))
                            if t.eq_ignore_ascii_case("IBM") || t.eq_ignore_ascii_case("Microsoft") => {}
                        ("Implementation", _) => {
                            return Err(unsupported(format!(
                                "{function}: Implementation must be \"IBM\" or \"Microsoft\""
                            )));
                        }
                        ("BinaryCodePage", Arg::Null) => {}
                        ("BinaryCodePage", Arg::Number(n)) if *n == 0.0 => {}
                        ("BinaryCodePage", _) => {
                            return Err(unsupported(format!(
                                "{function}: bicraft reads FOR BIT DATA columns as binary only (BinaryCodePage = 0)"
                            )));
                        }
                        ("HierarchicalNavigation" | "UseDb2ConnectGateway", v) => {
                            if logical(function, name, v)? == Some(true) {
                                return Err(unsupported(format!(
                                    "{function}: option `{name} = true` is not supported by bicraft"
                                )));
                            }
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
        Ok(Box::new(Db2Source {
            flavor: self.flavor,
            server,
            server_text,
            // Db2 names databases in upper case; Informix's are sent as written
            database: if informix {
                database
            } else {
                database.to_ascii_uppercase()
            },
            collection,
            query,
            settings,
            credentials: Arc::clone(&self.credentials),
            tls: self.tls()?,
            conn: None,
            listing: None,
            tables: HashMap::new(),
            told: self.told.as_ref().map(|t| t.of_call(function, args)),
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
struct Db2Source {
    flavor: Flavor,
    server: server::Server,
    server_text: String,
    database: String,
    collection: String,
    query: Option<String>,
    settings: Settings,
    credentials: CredentialProvider,
    tls: Arc<ClientConfig>,
    conn: Option<Conn>,
    listing: Option<Vec<Object>>,
    /// Columns of a table by its quoted name.
    tables: HashMap<String, Vec<RemoteColumn>>,
    /// What the server said to the other sources of the question ([`Db2Source::shared`]).
    told: Option<Asks>,
}

/// Most navigation entries listed.
const MAX_LISTING: usize = 100_000;

fn text_at(row: &[RemoteValue], i: usize) -> Option<String> {
    match row.get(i) {
        Some(RemoteValue::Text(t)) => Some(t.trim_end().to_string()),
        _ => None,
    }
}

/// Types the columns of an answer named by `logical` so: their places.
fn as_logical(columns: &mut [RemoteColumn], logical: &[String]) -> Vec<usize> {
    let mut at = Vec::new();
    for (i, c) in columns.iter_mut().enumerate() {
        if c.ty == RemoteType::Int16 && logical.contains(&c.name) {
            c.ty = RemoteType::Logical;
            at.push(i);
        }
    }
    at
}

fn read_logical(row: &mut [RemoteValue], at: &[usize]) {
    for i in at {
        if let Some(v) = row.get_mut(*i)
            && let RemoteValue::Int(n) = v
        {
            *v = RemoteValue::Logical(*n != 0);
        }
    }
}

impl Db2Source {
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
        told.ask(&(c.user, c.password.text()), what, || ask(self))
    }

    /// The product named in messages.
    fn label(&self) -> &'static str {
        match self.flavor {
            Flavor::Db2 => "Db2",
            Flavor::Informix => "Informix",
        }
    }

    /// `e` with its message naming Informix instead of Db2 (the client's messages say `Db2:`).
    fn relabel(&self, mut e: ConnectError) -> ConnectError {
        if self.flavor == Flavor::Informix
            && let Some(rest) = e.message.strip_prefix("Db2:")
        {
            e.message = format!("Informix:{rest}");
        }
        e
    }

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
                collection: &self.collection,
                tls: Arc::clone(&self.tls),
                connect_timeout: self.settings.connect_timeout,
                command_timeout: self.settings.command_timeout,
                max_reply: self.settings.max_reply_bytes,
                max_value: self.settings.max_value_bytes,
            };
            let c = conn::open(&target).map_err(|e| self.relabel(e))?;
            self.conn = Some(c);
        }
        self.conn
            .as_mut()
            .ok_or_else(|| ConnectError::new(ConnectErrorKind::Network, "Db2: no connection"))
    }

    /// Runs `sql`; a failure drops the connection (it may stop in the middle of an answer).
    fn run(&mut self, sql: &str, max_rows: usize) -> Result<ResultSet, ConnectError> {
        let r = self.connect()?.query(sql, max_rows);
        if r.is_err() {
            self.conn = None;
        }
        r.map_err(|e| self.relabel(e))
    }

    fn objects(&mut self) -> Result<Vec<Object>, ConnectError> {
        if let Some(l) = &self.listing {
            return Ok(l.clone());
        }
        let list = self.shared("tables", Self::ask_objects)?;
        self.listing = Some(list.clone());
        Ok(list)
    }

    fn ask_objects(&mut self) -> Result<Vec<Object>, ConnectError> {
        let listing = match self.flavor {
            Flavor::Informix => sql::OBJECTS_INFORMIX,
            Flavor::Db2 => sql::objects(&self.connect()?.product.clone()),
        };
        let r = self.run(listing, MAX_LISTING)?;
        Ok(r.rows
            .iter()
            .filter_map(|row| {
                Some(Object {
                    schema: text_at(row, 0)?,
                    item: text_at(row, 1)?,
                    view: sql::is_view(&text_at(row, 2)?),
                })
            })
            .collect())
    }

    /// The quoted name of the table at `path`.
    fn table(&mut self, path: &[String]) -> Result<String, ConnectError> {
        let label = self.label();
        let [name] = path else {
            return Err(unsupported(format!(
                "this {label} navigation path is not a table"
            )));
        };
        let list = self.objects()?;
        let o = list
            .iter()
            .find(|o| format!("{}.{}", o.schema, o.item) == *name)
            .ok_or_else(|| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("{label}: no table or view `{name}`"),
                )
            })?;
        Ok(sql::path_for(self.flavor, &[&o.schema, &o.item]))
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
        let described = self.connect()?.describe(&sql::columns(name));
        let mut cols: Vec<RemoteColumn> = match described {
            Ok(d) => d.iter().map(types::column).collect(),
            Err(e) => {
                self.conn = None;
                return Err(self.relabel(e));
            }
        };
        self.say_booleans(name, &mut cols)?;
        Ok(cols)
    }

    /// Db2 for Linux, UNIX and Windows describes and sends a `BOOLEAN` column as a `SMALLINT` to a client
    /// of this level (observed on 11.5.8): its catalog tells which of the table's columns are.
    fn say_booleans(&mut self, name: &str, cols: &mut [RemoteColumn]) -> Result<(), ConnectError> {
        let small = |c: &RemoteColumn| c.ty == RemoteType::Int16;
        if self.flavor != Flavor::Db2
            || !cols.iter().any(small)
            || !self.connect()?.product.starts_with("SQL")
        {
            return Ok(());
        }
        let Some(o) = self
            .objects()?
            .iter()
            .find(|o| sql::path(&[&o.schema, &o.item]) == name)
            .cloned()
        else {
            return Ok(());
        };
        let text = sql::booleans(&o.schema, &o.item)
            .map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))?;
        // (a user may not read the catalog: the column stays a number)
        let Ok(listed) = self.run(&text, MAX_LISTING) else {
            return Ok(());
        };
        let booleans: Vec<String> = listed.rows.iter().filter_map(|r| text_at(r, 0)).collect();
        for c in cols.iter_mut().filter(|c| small(c) && booleans.contains(&c.name)) {
            c.ty = RemoteType::Logical;
        }
        Ok(())
    }

    /// The columns of the answer to `q` that are `BOOLEAN`s sent as numbers ([`Db2Source::say_booleans`]).
    fn sent_as_numbers(&mut self, q: &RemoteQuery) -> Result<Vec<String>, ConnectError> {
        let logical = |c: &RemoteColumn| c.ty == RemoteType::Logical;
        if q.table.is_empty() {
            return Ok(Vec::new());
        }
        let name = self.table(&q.table)?;
        let mut out: Vec<String> = (self.table_columns(&name)?.into_iter())
            .filter(logical)
            .map(|c| c.name)
            .collect();
        for j in &q.joins {
            let name = self.table(&j.table)?;
            let theirs = self.table_columns(&name)?;
            let of = |c: &str| theirs.iter().any(|x| x.name == c && logical(x));
            out.extend(j.columns.iter().filter(|(c, _)| of(c)).map(|(_, n)| n.clone()));
        }
        if let Some(g) = &q.group {
            out.retain(|c| g.keys.contains(c));
        }
        Ok(out)
    }

    /// The statement that reads `q`'s rows: the native query, or the folded one.
    fn statement(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        if q.table.is_empty() {
            return self
                .query
                .clone()
                .ok_or_else(|| unsupported(format!("a {} navigation table has no rows", self.label())));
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
        sql::select_for(self.flavor, q, &name, &cols, &joined)
            .map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))
    }
}

impl Source for Db2Source {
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
            return Err(unsupported(format!(
                "this {} navigation path has no children",
                self.label()
            )));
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
        if path.is_empty() { &["Schema", "Item"] } else { &[] }
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let name = self.table(path)?;
        self.table_columns(&name)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let text = self.statement(q)?;
        let logical = self.sent_as_numbers(q)?;
        self.run(&text, max_rows).map(|mut r| {
            let at = as_logical(&mut r.columns, &logical);
            r.rows.iter_mut().for_each(|row| read_logical(row, &at));
            RemoteRows {
                columns: r.columns,
                rows: r.rows,
            }
        })
    }

    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let text = self.statement(q)?;
        let logical = self.sent_as_numbers(q)?;
        let mut chunks = Chunks::new(chunk);
        let mut said: Option<(Vec<RemoteColumn>, Vec<usize>)> = None;
        let r = self.connect()?.query_each(&text, max_rows, &mut |cols, mut row| {
            if logical.is_empty() {
                return chunks.row(cols, row);
            }
            let (cols, at) = said.get_or_insert_with(|| {
                let mut cols = cols.to_vec();
                let at = as_logical(&mut cols, &logical);
                (cols, at)
            });
            read_logical(&mut row, at);
            chunks.row(cols, row)
        });
        let r = r.map(|mut cols| {
            as_logical(&mut cols, &logical);
            cols
        });
        if r.is_err() || chunks.failed() {
            // stopped in the middle of an answer: the connection is not reused
            self.conn = None;
        }
        chunks.finish(r.map_err(|e| self.relabel(e))?)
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

    /// Db2's own dialect only.
    fn folds_having(&self) -> bool {
        self.flavor == Flavor::Db2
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

    fn root_is_table(&self) -> bool {
        self.query.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_checked() {
        let c = Db2Connector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let open = |args: Vec<Arg>| c.open(FUNCTION, &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert!(open(vec![t("srv:50001"), t("sample")]).is_ok());
        assert!(
            open(vec![
                t("srv"),
                t("SAMPLE"),
                rec(vec![("Query", t("select 1 from sysibm.sysdummy1"))])
            ])
            .is_ok()
        );
        for ok in [
            ("CreateNavigationProperties", Arg::Logical(false)),
            ("CommandTimeout", Arg::Duration(60_000)),
            ("ConnectionTimeout", Arg::Duration(5_000)),
            ("Implementation", t("Microsoft")),
            ("PackageCollection", t("mycoll")),
            ("BinaryCodePage", Arg::Number(0.0)),
            ("HierarchicalNavigation", Arg::Logical(false)),
            ("UseDb2ConnectGateway", Arg::Null),
        ] {
            assert!(
                open(vec![t("srv"), t("db"), rec(vec![ok.clone()])]).is_ok(),
                "{ok:?}"
            );
        }
        for bad in [
            ("CommandTimeout", Arg::Duration(5)),
            ("HierarchicalNavigation", Arg::Logical(true)),
            ("Implementation", t("ODBC")),
            ("PackageCollection", t("no spaces")),
            ("BinaryCodePage", Arg::Number(1208.0)),
            ("Bogus", Arg::Null),
            ("Query", t(" ")),
        ] {
            assert!(
                open(vec![t("srv"), t("db"), rec(vec![bad.clone()])]).is_err(),
                "{bad:?}"
            );
        }
        assert!(open(vec![t("srv"), t("")]).is_err());
        assert!(open(vec![t("srv"), t("a-very-long-database-name")]).is_err());
        assert!(open(vec![t("a b"), t("db")]).is_err());
        assert!(open(vec![t("srv")]).is_err());
        assert!(c.handles("DB2.Database") && !c.handles("MySQL.Database"));
        assert_eq!(format!("{:?}", Password::new("secret")), "Password(***)");
    }

    #[test]
    fn informix_options_are_its_own() {
        let c = Db2Connector::informix(Arc::new(|_| Err("none".into())), Settings::default());
        let open = |args: Vec<Arg>| c.open(INFORMIX_FUNCTION, &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert!(c.handles("Informix.Database") && !c.handles("DB2.Database"));
        assert_eq!(c.name(), "informix");
        assert!(open(vec![t("ifx.example.com:9089"), t("stores_demo")]).is_ok());
        for ok in [
            ("Query", t("select tabname from systables")),
            ("CommandTimeout", Arg::Duration(60_000)),
            ("ConnectionTimeout", Arg::Duration(5_000)),
            ("HierarchicalNavigation", Arg::Logical(false)),
            ("CreateNavigationProperties", Arg::Logical(true)),
        ] {
            assert!(
                open(vec![t("h:9089"), t("db"), rec(vec![ok.clone()])]).is_ok(),
                "{ok:?}"
            );
        }
        // Db2's own options are not Informix's
        for bad in [
            ("PackageCollection", t("NULLID")),
            ("Implementation", t("IBM")),
            ("HierarchicalNavigation", Arg::Logical(true)),
        ] {
            assert!(
                open(vec![t("h:9089"), t("db"), rec(vec![bad.clone()])]).is_err(),
                "{bad:?}"
            );
        }
        // Informix has no usual DRDA port: the server text names it
        assert!(open(vec![t("h"), t("db")]).is_err());
        assert!(open(vec![t("h:9089"), t("1db")]).is_err());
    }
}
