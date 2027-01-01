//! L3: the SAP HANA connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["saphana"]`), it runs the M function Power BI Desktop writes for
//! SAP HANA, `SapHana.Database(server, options)`, over SAP HANA's SQL Command Network Protocol
//! ([`proto`], [`types`]) on TCP, encrypted with TLS ([`tls`]) unless the caller turns that off
//! (never for an SAP HANA Cloud host), signing in with a user name and password (SCRAM,
//! [`auth`]):
//!
//! - navigation: the tables and views the user may read outside SAP HANA's own schemas (`Name`
//!   `schema.item`, `Schema`, `Item`, `Kind` `Table`/`View`);
//! - the folded query of a table ([`bicraft_data::connect::RemoteQuery`]: columns, row filter,
//!   sort, row limit, grouping, left joins) as one `SELECT` ([`sql`]); `[Query = "…"]` and
//!   `Value.NativeQuery` on the server's node run the native statement as given, and nothing
//!   folds into it;
//! - SAP HANA's types mapped to M types ([`types`]); SQL errors become catchable
//!   `DataSource.Error`s ("SAP HANA: SQL error 259 (HY000): …"), a refused sign-in a credentials
//!   error.
//!
//! Network access goes only to the server the query names. The credentials come from a
//! [`CredentialProvider`] the caller supplies, asked when the first connection opens; they are
//! never logged, displayed or written. No real SAP HANA server has been reached yet: the
//! protocol is implemented from SAP's public reference and tested against the fake server of
//! [`fake`]. See `docs/formats/hana.md`.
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
pub mod cesu;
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

pub use crate::conn::{CLIENT_ID, DATA_FORMAT, FETCH_SIZE};
use crate::conn::{Conn, ResultSet};

/// The environment variables the engine's default credential provider and [`Settings::from_env`]
/// read.
pub const USER_ENV: &str = "BICRAFT_SAPHANA_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_SAPHANA_PASSWORD";
pub const CA_FILE_ENV: &str = "BICRAFT_SAPHANA_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_SAPHANA_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_SAPHANA_ENCRYPT";

/// The M function this connector runs.
pub const FUNCTION: &str = "SapHana.Database";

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

/// An SAP HANA user name and its password.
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
    /// Encrypt the connection with TLS (the default); false connects without TLS, except to an
    /// SAP HANA Cloud host.
    pub encrypt: bool,
    /// Accept any server certificate (still encrypted, but not authenticated).
    pub trust_server_certificate: bool,
    /// More trusted CA certificates (DER), beside the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest single value read (bytes).
    pub max_value_bytes: usize,
    /// Largest reply read (bytes).
    pub max_reply_bytes: usize,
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
            max_reply_bytes: 512 << 20,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_SAPHANA_CA_FILE` (a PEM file of CA certificates),
    /// `BICRAFT_SAPHANA_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and `BICRAFT_SAPHANA_ENCRYPT`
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

/// The SAP HANA connector ([`Connector`] named `saphana`).
pub struct HanaConnector {
    credentials: CredentialProvider,
    settings: Settings,
    tls: Mutex<Option<Arc<ClientConfig>>>,
    told: Option<Told>,
}

impl HanaConnector {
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

    fn tls(&self, settings: &Settings) -> Result<Option<Arc<ClientConfig>>, ConnectError> {
        if !settings.encrypt {
            return Ok(None);
        }
        tls::TLS
            .cached_config(
                &self.tls,
                &settings.extra_roots,
                settings.trust_server_certificate,
            )
            .map(Some)
    }
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

impl Connector for HanaConnector {
    fn name(&self) -> &'static str {
        "saphana"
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
        // SAP HANA Cloud takes encrypted connections only: nothing, not even a proof of the
        // password, goes to it over plain TCP
        if !self.settings.encrypt && server::is_cloud(&server.host) {
            return Err(ConnectError::new(
                ConnectErrorKind::Network,
                format!(
                    "SAP HANA: `{}` is an SAP HANA Cloud server, which takes encrypted connections only; \
                     bicraft does not connect to it without TLS (unset {ENCRYPT_ENV}=0)",
                    server.host
                ),
            ));
        }
        if args.len() > 2 {
            return Err(unsupported(format!("{function} takes at most 2 arguments")));
        }
        let mut settings = self.settings.clone();
        let mut query = None;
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
                        ("Implementation", Arg::Null) => {}
                        ("Implementation", Arg::Text(t)) if t.trim() == "2.0" => {}
                        ("Implementation", _) => {
                            return Err(unsupported(format!("{function}: Implementation must be \"2.0\"")));
                        }
                        ("EnableColumnBinding", Arg::Null | Arg::Logical(_)) => {}
                        ("EnableColumnBinding", _) => {
                            return Err(unsupported(format!(
                                "{function}: EnableColumnBinding must be a logical value"
                            )));
                        }
                        // which hosts of a distributed system statements go to: bicraft
                        // connects to the one host named
                        ("Distribution", _) => {}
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
        Ok(Box::new(HanaSource {
            server,
            server_text,
            query,
            tls: self.tls(&settings)?,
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
struct HanaSource {
    server: server::Server,
    server_text: String,
    query: Option<String>,
    settings: Settings,
    credentials: CredentialProvider,
    tls: Option<Arc<ClientConfig>>,
    conn: Option<Conn>,
    listing: Option<Vec<Object>>,
    /// Columns of a table by its quoted name.
    tables: HashMap<String, Vec<RemoteColumn>>,
    /// What the server said to the other sources of the question ([`HanaSource::shared`]).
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

impl HanaSource {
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
                host: &self.server.host,
                port: self.server.port,
                user: &credential.user,
                password: credential.password.text(),
                tls: self.tls.clone(),
                connect_timeout: self.settings.connect_timeout,
                command_timeout: self.settings.command_timeout,
                max_reply: self.settings.max_reply_bytes,
                max_value: self.settings.max_value_bytes,
            };
            self.conn = Some(conn::open(&target)?);
        }
        self.conn
            .as_mut()
            .ok_or_else(|| ConnectError::new(ConnectErrorKind::Network, "SAP HANA: no connection"))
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
        let r = self.run(sql::OBJECTS, MAX_LISTING)?;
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
        let [name] = path else {
            return Err(unsupported("this SAP HANA navigation path is not a table"));
        };
        let list = self.objects()?;
        let o = list
            .iter()
            .find(|o| format!("{}.{}", o.schema, o.item) == *name)
            .ok_or_else(|| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("SAP HANA: no table or view `{name}`"),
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
                .ok_or_else(|| unsupported("an SAP HANA navigation table has no rows"));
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

impl Source for HanaSource {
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
            return Err(unsupported("this SAP HANA navigation path has no children"));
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

    fn folds_group(&self) -> bool {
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

    fn root_is_table(&self) -> bool {
        self.query.is_some()
    }

    /// The server's node (the connector call's root) runs the statement as written, like the
    /// `Query` option. `EXECUTEDIRECT` binds no parameters and nothing folds into the statement,
    /// so parameters and `EnableFolding = true` are refused.
    fn native_query(
        &mut self,
        path: &[String],
        native: &NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        if !path.is_empty() || self.query.is_some() {
            return Err(unsupported(
                "Value.NativeQuery: give the server (SapHana.Database)",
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
                "Value.NativeQuery: the SAP HANA connector binds no parameters; write the values in the query",
            ));
        }
        if native.fold {
            return Err(unsupported(
                "Value.NativeQuery: EnableFolding is not supported by the SAP HANA connector",
            ));
        }
        Ok(Some(Box::new(HanaSource {
            server: self.server.clone(),
            server_text: self.server_text.clone(),
            query: Some(native.query.clone()),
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
        let c = HanaConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let open = |args: Vec<Arg>| c.open(FUNCTION, &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert!(open(vec![t("srv:30015")]).is_ok());
        assert!(open(vec![t("srv"), rec(vec![("Query", t("SELECT 1 FROM DUMMY"))])]).is_ok());
        for ok in [
            ("Implementation", t("2.0")),
            ("CommandTimeout", Arg::Duration(60_000)),
            ("ConnectionTimeout", Arg::Duration(5_000)),
            ("EnableColumnBinding", Arg::Logical(true)),
            ("Distribution", Arg::Number(3.0)),
        ] {
            assert!(open(vec![t("srv"), rec(vec![ok.clone()])]).is_ok(), "{ok:?}");
        }
        for bad in [
            ("CommandTimeout", Arg::Duration(5)),
            ("Implementation", t("1.0")),
            ("EnableColumnBinding", t("yes")),
            ("Bogus", Arg::Null),
            ("Query", t(" ")),
        ] {
            assert!(open(vec![t("srv"), rec(vec![bad.clone()])]).is_err(), "{bad:?}");
        }
        assert!(open(vec![t("a b")]).is_err());
        assert!(open(vec![]).is_err());
        assert!(open(vec![t("srv"), Arg::Null, Arg::Null]).is_err());
        assert!(c.handles("SapHana.Database") && !c.handles("DB2.Database"));
        assert_eq!(format!("{:?}", Password::new("secret")), "Password(***)");
    }

    #[test]
    fn native_queries_run_on_the_server_without_parameters() {
        let c = HanaConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let mut root = c.open(FUNCTION, &[Arg::Text("srv".into())]).unwrap();
        let native = |query: &str, parameters: Arg, fold: bool| NativeQuery {
            query: query.into(),
            parameters,
            fold,
        };
        let q = "SELECT 1 FROM DUMMY";
        let mut t = root
            .native_query(&[], &native(q, Arg::Null, false))
            .unwrap()
            .unwrap();
        assert!(t.root_is_table() && !t.root_folds());
        assert_eq!(t.native(&RemoteQuery::default()).unwrap().as_deref(), Some(q));
        for refused in [
            native(q, Arg::Record(vec![("p".into(), Arg::Number(1.0))]), false),
            native(q, Arg::List(vec![Arg::Number(1.0)]), false),
            native(q, Arg::Null, true),
            native(" ", Arg::Null, false),
        ] {
            assert!(root.native_query(&[], &refused).is_err(), "{refused:?}");
        }
        assert!(
            root.native_query(&["SHOP.ORDERS".into()], &native(q, Arg::Null, false))
                .is_err()
        );
        assert!(t.native_query(&[], &native(q, Arg::Null, false)).is_err());
    }
}
