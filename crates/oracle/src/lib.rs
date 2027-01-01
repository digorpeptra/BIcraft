//! L3: the Oracle Database connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["oracle"]`), it runs the M function Power BI Desktop writes for
//! Oracle, `Oracle.Database(server, options)`, over Oracle Net (TNS packets, [`proto`]) and its
//! two-task protocol (TTC) on TCP, or TLS for a `tcps://` server ([`tls`]), signing in with a user
//! name and password (O5LOGON with the 12c or 11g verifier, [`auth`]):
//!
//! - navigation: the tables and views the user may read outside the schemas Oracle maintains
//!   (`Name` `SCHEMA.TABLE`, `Schema`, `Item`, `Kind` `Table`/`View`), or with
//!   `HierarchicalNavigation = true` the schemas first, then their tables and views;
//! - the folded query of a table ([`bicraft_data::connect::RemoteQuery`]: columns, row filter,
//!   sort, row limit) as one `SELECT` ([`sql`]); `[Query = "…"]` and `Value.NativeQuery` on the
//!   server's node run the native statement as given, and nothing folds into it;
//! - Oracle's types mapped to M types ([`types`]); server errors become catchable
//!   `DataSource.Error`s ("Oracle: ORA-00942: …"), a refused sign-in a credentials error.
//!
//! Network access goes to the server the query names, and to the address its listener redirects
//! to. The credentials come from a [`CredentialProvider`] the caller supplies, asked when the
//! first connection opens; they are never logged, displayed or written. No real Oracle Database
//! has been reached yet: the protocol is implemented from docs/formats/oracle.md and tested
//! against the fake server of [`fake`].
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
    Arg, Chunks, ConnectError, ConnectErrorKind, Connector, NativeQuery, NavEntry, RemoteColumn, RemoteQuery,
    RemoteRows, RemoteValue, Source,
};
use bicraft_data::told::{Asks, Told};
use rustls::ClientConfig;

use crate::conn::{Conn, ResultSet};
pub use crate::conn::{DRIVER_NAME, FETCH_ROWS, ServerError, error_info, read_answer};

/// The environment variables the engine's default credential provider and [`Settings::from_env`]
/// read.
pub const USER_ENV: &str = "BICRAFT_ORACLE_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_ORACLE_PASSWORD";
pub const CA_FILE_ENV: &str = "BICRAFT_ORACLE_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_ORACLE_TRUST_SERVER_CERTIFICATE";

/// The M function this connector runs.
pub const FUNCTION: &str = "Oracle.Database";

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

/// An Oracle user name and its password.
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
    /// Accept any server certificate of a `tcps://` server (still encrypted, but not
    /// authenticated).
    pub trust_server_certificate: bool,
    /// More trusted CA certificates (DER), beside the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest single value read (bytes).
    pub max_value_bytes: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            command_timeout: Duration::from_secs(10 * 60),
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            max_value_bytes: 256 << 20,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_ORACLE_CA_FILE` (a PEM file of CA certificates) and
    /// `BICRAFT_ORACLE_TRUST_SERVER_CERTIFICATE` (`1`/`true`) applied.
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

/// The Oracle connector ([`Connector`] named `oracle`).
pub struct OracleConnector {
    credentials: CredentialProvider,
    settings: Settings,
    tls: Mutex<Option<Arc<ClientConfig>>>,
    told: Option<Told>,
}

impl OracleConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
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

    fn tls(&self, server: &server::Server) -> Result<Option<Arc<ClientConfig>>, ConnectError> {
        if !server.tls {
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

impl Connector for OracleConnector {
    fn name(&self) -> &'static str {
        "oracle"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let server_text = match args.first() {
            Some(Arg::Text(t)) => t.clone(),
            _ => return Err(unsupported(format!("{function}: the server must be text"))),
        };
        let server = server::parse(&server_text).map_err(unsupported)?;
        if args.len() > 2 {
            return Err(unsupported(format!("{function} takes at most 2 arguments")));
        }
        let mut settings = self.settings.clone();
        let mut query = None;
        let mut hierarchical = false;
        match args.get(1) {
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
                        ("HierarchicalNavigation", Arg::Logical(b)) => hierarchical = *b,
                        ("HierarchicalNavigation", Arg::Null) => {}
                        // relationship columns in the navigation table: BIcraft adds none
                        ("CreateNavigationProperties", Arg::Logical(_) | Arg::Null) => {}
                        (n @ ("HierarchicalNavigation" | "CreateNavigationProperties"), _) => {
                            return Err(unsupported(format!("{function}: {n} must be a logical value")));
                        }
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
        Ok(Box::new(OracleSource {
            tls: self.tls(&server)?,
            server,
            server_text,
            query,
            hierarchical,
            settings,
            credentials: Arc::clone(&self.credentials),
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
struct OracleSource {
    server: server::Server,
    server_text: String,
    query: Option<String>,
    hierarchical: bool,
    settings: Settings,
    credentials: CredentialProvider,
    tls: Option<Arc<ClientConfig>>,
    conn: Option<Conn>,
    listing: Option<Vec<Object>>,
    /// Columns of a table by its quoted name.
    tables: HashMap<String, Vec<RemoteColumn>>,
    /// What the server said to the other sources of the question ([`OracleSource::shared`]).
    told: Option<Asks>,
}

/// Most navigation entries listed.
const MAX_LISTING: usize = 100_000;

fn text_at(row: &[RemoteValue], i: usize) -> Option<String> {
    match row.get(i) {
        Some(RemoteValue::Text(t)) => Some(t.clone()),
        _ => None,
    }
}

fn entry(o: &Object, name: String) -> NavEntry {
    NavEntry {
        name,
        kind: if o.view { "View" } else { "Table" }.to_string(),
        leaf: true,
        fields: vec![
            ("Schema".into(), o.schema.clone()),
            ("Item".into(), o.item.clone()),
        ],
    }
}

impl OracleSource {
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

    fn connect(&mut self) -> Result<&mut Conn, ConnectError> {
        if self.conn.is_none() {
            let credential = (self.credentials)(&self.server_text)
                .map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?;
            let target = conn::Target {
                server: &self.server,
                user: &credential.user,
                password: credential.password.text(),
                tls: self.tls.clone(),
                connect_timeout: self.settings.connect_timeout,
                command_timeout: self.settings.command_timeout,
                max_value: self.settings.max_value_bytes,
            };
            self.conn = Some(conn::open(&target)?);
        }
        self.conn
            .as_mut()
            .ok_or_else(|| ConnectError::new(ConnectErrorKind::Network, "Oracle: no connection"))
    }

    /// Runs `sql`; a failure drops the connection (it may stop in the middle of an answer).
    fn run(&mut self, sql: &str, max_rows: usize) -> Result<ResultSet, ConnectError> {
        let r = self.connect()?.query(sql, max_rows);
        if r.is_err() {
            self.conn = None;
        }
        r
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
        let r = self.run(&sql::objects(), MAX_LISTING)?;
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
        let list = self.objects()?;
        let found = match (self.hierarchical, path) {
            (false, [name]) => list.iter().find(|o| format!("{}.{}", o.schema, o.item) == *name),
            (true, [schema, item]) => list.iter().find(|o| o.schema == *schema && o.item == *item),
            _ => return Err(unsupported("this Oracle navigation path is not a table")),
        };
        let o = found.ok_or_else(|| {
            ConnectError::new(
                ConnectErrorKind::DataSource,
                format!("Oracle: no table or view `{}`", path.join(".")),
            )
        })?;
        Ok(sql::path(&[&o.schema, &o.item]))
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
        let cols = match described {
            Ok(c) => c,
            Err(e) => {
                self.conn = None;
                return Err(e);
            }
        };
        Ok(cols)
    }

    /// The statement that reads `q`'s rows: the native query, or the folded one.
    fn statement(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        if q.table.is_empty() {
            return self
                .query
                .clone()
                .ok_or_else(|| unsupported("an Oracle navigation table has no rows"));
        }
        self.select(q)
    }

    fn select(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        let name = self.table(&q.table)?;
        let cols = self.table_columns(&name)?;
        sql::select(q, &name, &cols).map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))
    }
}

impl Source for OracleSource {
    fn lookup(
        &mut self,
        _path: &[String],
        _name: &str,
        _kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        let list = self.objects()?;
        match (self.hierarchical, path) {
            (false, []) => Ok(list
                .iter()
                .map(|o| entry(o, format!("{}.{}", o.schema, o.item)))
                .collect()),
            (true, []) => {
                let mut schemas: Vec<&str> = list.iter().map(|o| o.schema.as_str()).collect();
                schemas.dedup();
                Ok(schemas
                    .into_iter()
                    .map(|s| NavEntry {
                        name: s.to_string(),
                        kind: "Schema".into(),
                        leaf: false,
                        fields: vec![("Schema".into(), s.to_string())],
                    })
                    .collect())
            }
            (true, [schema]) => Ok(list
                .iter()
                .filter(|o| o.schema == *schema)
                .map(|o| entry(o, o.item.clone()))
                .collect()),
            _ => Err(unsupported("this Oracle navigation path has no children")),
        }
    }

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        match (self.hierarchical, path) {
            (false, []) | (true, [_]) => &["Schema", "Item"],
            (true, []) => &["Schema"],
            _ => &[],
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
        self.run(&text, max_rows).map(|r| RemoteRows {
            columns: r.columns,
            rows: r.rows,
        })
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
            .query_each(&text, max_rows, &mut |cols, row| chunks.row(cols, row));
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

    fn root_is_table(&self) -> bool {
        self.query.is_some()
    }

    /// The server's node (the connector call's root) runs the statement as written, like the
    /// `Query` option. BIcraft binds no parameters and nothing folds into the statement, so
    /// parameters and `EnableFolding = true` are refused.
    fn native_query(
        &mut self,
        path: &[String],
        native: &NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        if !path.is_empty() || self.query.is_some() {
            return Err(unsupported(
                "Value.NativeQuery: give the server (Oracle.Database)",
            ));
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
            return Err(unsupported(
                "Value.NativeQuery: the Oracle connector binds no parameters; write the values in the query",
            ));
        }
        if native.fold {
            return Err(unsupported(
                "Value.NativeQuery: EnableFolding is not supported by the Oracle connector",
            ));
        }
        Ok(Some(Box::new(OracleSource {
            server: self.server.clone(),
            server_text: self.server_text.clone(),
            query: Some(native.query.clone()),
            hierarchical: self.hierarchical,
            settings: self.settings.clone(),
            credentials: Arc::clone(&self.credentials),
            tls: self.tls.clone(),
            conn: None,
            listing: None,
            tables: HashMap::new(),
            told: None,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_checked() {
        let c = OracleConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let open = |args: Vec<Arg>| c.open(FUNCTION, &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert!(open(vec![t("db:1521/orclpdb1")]).is_ok());
        assert!(open(vec![t("db"), rec(vec![("Query", t("SELECT 1 FROM DUAL"))])]).is_ok());
        for ok in [
            ("CommandTimeout", Arg::Duration(60_000)),
            ("ConnectionTimeout", Arg::Duration(5_000)),
            ("HierarchicalNavigation", Arg::Logical(true)),
            ("CreateNavigationProperties", Arg::Logical(false)),
        ] {
            assert!(open(vec![t("db"), rec(vec![ok.clone()])]).is_ok(), "{ok:?}");
        }
        for bad in [
            ("CommandTimeout", Arg::Duration(5)),
            ("HierarchicalNavigation", t("yes")),
            ("Bogus", Arg::Null),
            ("Query", t(" ")),
        ] {
            assert!(open(vec![t("db"), rec(vec![bad.clone()])]).is_err(), "{bad:?}");
        }
        assert!(open(vec![t("(DESCRIPTION=(ADDRESS=(HOST=h)))")]).is_err());
        assert!(open(vec![]).is_err());
        assert!(open(vec![t("db"), Arg::Null, Arg::Null]).is_err());
        assert!(c.handles("Oracle.Database") && !c.handles("SapHana.Database"));
        assert_eq!(format!("{:?}", Password::new("secret")), "Password(***)");
    }

    #[test]
    fn native_queries_run_on_the_server_without_parameters() {
        let c = OracleConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let mut root = c.open(FUNCTION, &[Arg::Text("db".into())]).unwrap();
        let native = |query: &str, parameters: Arg, fold: bool| NativeQuery {
            query: query.into(),
            parameters,
            fold,
        };
        let q = "SELECT 1 FROM DUAL";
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
        assert!(t.native_query(&[], &native(q, Arg::Null, false)).is_err());
    }
}
