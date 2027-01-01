//! L3: the ClickHouse connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["clickhouse"]`), it runs the M function Power BI Desktop
//! writes for ClickHouse, `ClickHouse.Database(server, port, database?, options?)` (Microsoft
//! Learn, *ClickHouse* connector), over ClickHouse's HTTP interface ([`client`]), HTTPS unless
//! the caller turns encryption off, signing in with a user name and password:
//!
//! - navigation: the databases (`Kind = "Database"`), then their tables and views (`"Table"`,
//!   `"View"`), by `Name` and `Kind`; with a `database` argument, that database alone;
//! - the folded query of a table ([`bicraft_data::connect::RemoteQuery`]: columns, row filter,
//!   sort, row limit, grouping, left joins) as one `SELECT` in ClickHouse's SQL ([`sql`]);
//! - ClickHouse's types mapped to M types ([`types`]); SQL errors become catchable
//!   `DataSource.Error`s ("ClickHouse: Code: 60. DB::Exception: …"), a refused sign-in a
//!   credentials error.
//!
//! The answers are read as they arrive, each bounded in time, bytes and rows. The interface is
//! implemented from ClickHouse's public documentation, tested against the fake server of [`fake`]
//! and, when one is named, against a real server (`tests/fake_clickhouse/real_server.rs`). See
//! `docs/formats/clickhouse.md`.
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
pub mod reply;
pub mod sql;
pub mod types;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    Arg, Chunks, ConnectError, ConnectErrorKind, Connector, Literal, NavEntry, Pred, RemoteColumn,
    RemoteQuery, RemoteRows, RemoteType, RemoteValue, Source,
};
use bicraft_data::told::{Asks, Told};

pub use client::FORMAT;
pub use reply::read_answer;

/// The environment variables the engine's default credential provider and [`Settings::from_env`]
/// read.
pub const USER_ENV: &str = "BICRAFT_CLICKHOUSE_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_CLICKHOUSE_PASSWORD";
pub const CA_FILE_ENV: &str = "BICRAFT_CLICKHOUSE_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_CLICKHOUSE_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_CLICKHOUSE_ENCRYPT";

/// The M function this connector runs.
pub const FUNCTION: &str = "ClickHouse.Database";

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

/// A ClickHouse user name and its password.
#[derive(Debug, Clone)]
pub struct Credential {
    pub user: String,
    pub password: Password,
}

/// Where the credentials of a server come from, asked with the server's host when the first
/// statement runs (`Err`: why there are none, shown to the user).
pub type CredentialProvider = Arc<dyn Fn(&str) -> Result<Credential, String> + Send + Sync>;

/// How the connector connects.
#[derive(Debug, Clone)]
pub struct Settings {
    pub connect_timeout: Duration,
    /// Longest time one statement may take, its whole answer read (`CommandTimeout`, or the
    /// `Timeout` option, of the query overrides it).
    pub command_timeout: Duration,
    /// Connect over HTTPS (the default); false connects over plain HTTP, unless the query's
    /// `SSLMode` option asks for TLS.
    pub encrypt: bool,
    /// Accept any server certificate (still encrypted, but not authenticated).
    pub trust_server_certificate: bool,
    /// Trusted CA certificates (DER) in place of the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest answer read (bytes).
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
    /// The defaults with `BICRAFT_CLICKHOUSE_CA_FILE` (a PEM file of CA certificates),
    /// `BICRAFT_CLICKHOUSE_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and `BICRAFT_CLICKHOUSE_ENCRYPT`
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

/// The host credentials and privacy levels key a server by: the host in lower case, without a
/// scheme, a port or a trailing `/`.
pub fn key(server: &str) -> String {
    host(server).unwrap_or_else(|_| server.trim().to_ascii_lowercase())
}

/// The host of the server argument: a DNS name or an address, without `http://` or `https://`
/// (Learn: the host is written without its protocol) and without a path; a `:port` is dropped
/// (the port is the function's second argument).
pub fn host(text: &str) -> Result<String, String> {
    host_port(text, DEFAULT_PORT).map(|(h, _)| h)
}

/// ClickHouse's HTTPS port, the Get data entry's default.
pub const DEFAULT_PORT: u16 = 8443;

/// The host of a server text as [`host`] reads it, and its `:port` (`default_port` when none).
pub fn host_port(text: &str, default_port: u16) -> Result<(String, u16), String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let t = if lower.starts_with("https://") || lower.starts_with("http://") {
        t.split_once("://").map_or(t, |(_, r)| r)
    } else {
        t
    };
    bicraft_data::wire::host_port(t.trim_end_matches('/'), "ClickHouse", default_port)
}

/// The port argument: a whole number from 1 to 65535.
fn port(v: Option<&Arg>) -> Result<u16, ConnectError> {
    match v {
        Some(Arg::Number(n)) if n.fract() == 0.0 && (1.0..=65535.0).contains(n) => Ok(*n as u16),
        _ => Err(unsupported(format!(
            "{FUNCTION}: the port must be a whole number from 1 to 65535 (8443 for HTTPS, 8123 for HTTP)"
        ))),
    }
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// One option, from a record field or a `Key=Value` pair of the options text.
fn option(name: &str, v: &Arg, settings: &mut Settings, tls: &mut Option<bool>) -> Result<(), ConnectError> {
    let seconds = |v: &Arg| match v {
        Arg::Number(n) if n.fract() == 0.0 && (1.0..=86_400.0).contains(n) => {
            Ok(Duration::from_secs(*n as u64))
        }
        Arg::Text(t) => t
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=86_400).contains(n))
            .map(Duration::from_secs)
            .ok_or_else(|| unsupported(format!("{FUNCTION}: {name} must be from 1 to 86400 seconds"))),
        Arg::Duration(_) => bicraft_data::wire::duration(FUNCTION, name, v),
        _ => Err(unsupported(format!(
            "{FUNCTION}: {name} must be a number of seconds"
        ))),
    };
    match name.to_ascii_lowercase().as_str() {
        "timeout" | "commandtimeout" => settings.command_timeout = seconds(v)?,
        "connectiontimeout" => settings.connect_timeout = seconds(v)?,
        "sslmode" => match v {
            Arg::Text(t) => match t.trim().to_ascii_lowercase().as_str() {
                "require" => *tls = Some(true),
                // the connector's own setting decides
                "allow" | "prefer" | "" => {}
                "disable" | "none" => *tls = Some(false),
                other => return Err(unsupported(format!("{FUNCTION}: unknown SSLMode `{other}`"))),
            },
            Arg::Null => {}
            _ => return Err(unsupported(format!("{FUNCTION}: SSLMode must be text"))),
        },
        // text is always Unicode over HTTP
        "useunicode" => {}
        _ => {
            return Err(unsupported(format!(
                "{FUNCTION}: option `{name}` is not supported by bicraft (Timeout, ConnectionTimeout, SSLMode, UseUnicode)"
            )));
        }
    }
    Ok(())
}

/// The ClickHouse connector ([`Connector`] named `clickhouse`).
pub struct ClickHouseConnector {
    credentials: CredentialProvider,
    settings: Settings,
    told: Option<Told>,
}

impl ClickHouseConnector {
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

impl Connector for ClickHouseConnector {
    fn name(&self) -> &'static str {
        "clickhouse"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let host = match args.first() {
            Some(Arg::Text(t)) => host(t).map_err(unsupported)?,
            _ => return Err(unsupported(format!("{function}: the server must be text"))),
        };
        let port = port(args.get(1))?;
        let database = match args.get(2) {
            None | Some(Arg::Null) => None,
            Some(Arg::Text(t)) if t.trim().is_empty() => None,
            Some(Arg::Text(t)) => Some(t.clone()),
            Some(_) => return Err(unsupported(format!("{function}: the database must be text"))),
        };
        if args.len() > 4 {
            return Err(unsupported(format!("{function} takes at most 4 arguments")));
        }
        let mut settings = self.settings.clone();
        let mut tls = None;
        match args.get(3) {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                for (name, v) in fields {
                    option(name, v, &mut settings, &mut tls)?;
                }
            }
            // the ODBC driver's `Key=Value;…` text (Learn's examples)
            Some(Arg::Text(t)) => {
                for pair in t.split(';').filter(|p| !p.trim().is_empty()) {
                    let (k, v) = pair.split_once('=').ok_or_else(|| {
                        unsupported(format!("{function}: option `{}` has no value", pair.trim()))
                    })?;
                    option(
                        k.trim(),
                        &Arg::Text(v.trim().to_string()),
                        &mut settings,
                        &mut tls,
                    )?;
                }
            }
            Some(_) => {
                return Err(unsupported(format!(
                    "{function}: the options must be a record or Key=Value text"
                )));
            }
        }
        let tls = tls.unwrap_or(settings.encrypt);
        let client = client::Client::new(&host, port, tls, database.clone(), &settings)?;
        Ok(Box::new(ChSource {
            client: Arc::new(client),
            host,
            database,
            credentials: Arc::clone(&self.credentials),
            credential: None,
            listings: HashMap::new(),
            tables: HashMap::new(),
            told: self.told.as_ref().map(|t| t.of_call(function, args)),
        }))
    }
}

/// The navigation tree and queries of one connector call.
struct ChSource {
    client: Arc<client::Client>,
    host: String,
    /// The database argument: navigation shows it alone.
    database: Option<String>,
    credentials: CredentialProvider,
    credential: Option<Credential>,
    listings: HashMap<Vec<String>, Vec<NavEntry>>,
    /// Columns of a table by its quoted name.
    tables: HashMap<String, Vec<RemoteColumn>>,
    /// What the server said to the other sources of the question ([`ChSource::shared`]).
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

fn entry(name: String, kind: &str, leaf: bool) -> NavEntry {
    NavEntry {
        name,
        kind: kind.to_string(),
        leaf,
        fields: Vec::new(),
    }
}

impl ChSource {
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
        let Ok(c) = self.credential() else {
            return ask(self);
        };
        told.ask(&(c.user, c.password.text()), what, || ask(self))
    }

    fn credential(&mut self) -> Result<Credential, ConnectError> {
        if let Some(c) = &self.credential {
            return Ok(c.clone());
        }
        let c = (self.credentials)(&self.host)
            .map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?;
        self.credential = Some(c.clone());
        Ok(c)
    }

    /// Runs `statement`: its columns and rows, at most `max_rows`.
    fn run(&mut self, statement: &str, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let c = self.credential()?;
        let mut rows = Vec::new();
        let columns = self.client.run(&c, statement, max_rows, &mut |_, r| {
            rows.push(r);
            Ok(())
        })?;
        Ok(RemoteRows { columns, rows })
    }

    /// The quoted name of the table at `path` (`[database, table]`).
    fn table(&self, path: &[String]) -> Result<String, ConnectError> {
        match path {
            [db, t] => Ok(sql::path(&[db, t])),
            _ => Err(unsupported("a ClickHouse table is database.table")),
        }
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
        let cols = self.run(&sql::columns(name), 0)?.columns;
        Ok(cols)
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

    /// What is at `path`, asked of the server.
    fn ask_list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(match path {
            [] => match &self.database {
                Some(db) => vec![entry(db.clone(), "Database", false)],
                None => self
                    .run(sql::DATABASES, MAX_LISTING)?
                    .rows
                    .iter()
                    .filter_map(|r| text_at(r, 0))
                    .map(|n| entry(n, "Database", false))
                    .collect(),
            },
            [db] => {
                let statement = sql::tables(db).map_err(unsupported)?;
                self.run(&statement, MAX_LISTING)?
                    .rows
                    .iter()
                    .filter_map(|r| {
                        let name = text_at(r, 0)?;
                        let engine = text_at(r, 1).unwrap_or_default();
                        Some(entry(
                            name,
                            if sql::is_view(&engine) { "View" } else { "Table" },
                            true,
                        ))
                    })
                    .collect()
            }
            _ => {
                return Err(unsupported(
                    "ClickHouse navigation goes two levels deep (database, table)",
                ));
            }
        })
    }
}

impl Source for ChSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(match (path.len(), kind) {
            (0, Some("Database")) if self.database.as_ref().is_none_or(|d| d == name) => {
                Some(entry(name.to_string(), "Database", false))
            }
            (1, Some(k @ ("Table" | "View"))) => Some(entry(name.to_string(), k, true)),
            _ => None,
        })
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if let Some(l) = self.listings.get(path) {
            return Ok(l.clone());
        }
        let out = self.shared(&format!("in {path:?}"), |s| s.ask_list(path))?;
        self.listings.insert(path.to_vec(), out.clone());
        Ok(out)
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let name = self.table(path)?;
        self.table_columns(&name)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let text = self.select(q)?;
        self.run(&text, max_rows)
    }

    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let text = self.select(q)?;
        let c = self.credential()?;
        let mut chunks = Chunks::new(chunk);
        let r = self
            .client
            .run(&c, &text, max_rows, &mut |cols, row| chunks.row(cols, row));
        chunks.finish(r?)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        self.select(q).map(Some)
    }

    fn folds_sort(&self) -> bool {
        true
    }

    /// Not a comparison with a date its dates do not hold ([`sql::holds_date`]).
    fn folds_filter(&self, pred: &Pred) -> bool {
        !pred.compares(&|v| matches!(v, Literal::Date { year, .. } if !sql::holds_date(*year)))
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

    /// Not a `Float64` key with a `Decimal` or an `Int64` one: ClickHouse has no type for both
    /// (code 386).
    fn joins_types(&self, a: RemoteType, b: RemoteType) -> bool {
        let wide = |t: RemoteType| matches!(t, RemoteType::Decimal | RemoteType::Int64);
        !matches!((a, b), (RemoteType::Double, x) | (x, RemoteType::Double) if wide(x))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_and_options_are_checked() {
        let c = ClickHouseConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let open = |args: Vec<Arg>| c.open(FUNCTION, &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        let n = |x: f64| Arg::Number(x);
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert!(open(vec![t("ch.example.com"), n(8443.0)]).is_ok());
        assert!(open(vec![t("https://ch.example.com/"), n(8443.0), t("default")]).is_ok());
        assert!(
            open(vec![
                t("ch"),
                n(8123.0),
                Arg::Null,
                t("Timeout=600;UseUnicode=true;SSLMode=require")
            ])
            .is_ok()
        );
        assert!(
            open(vec![
                t("ch"),
                n(8123.0),
                Arg::Null,
                rec(vec![("Timeout", n(30.0)), ("SSLMode", t("disable"))])
            ])
            .is_ok()
        );
        for bad in [
            vec![t("ch")],
            vec![t("ch"), t("8123")],
            vec![t("ch"), n(0.0)],
            vec![t("ch"), n(70000.0)],
            vec![t("a b"), n(8123.0)],
            vec![t("ch"), n(8123.0), n(1.0)],
            vec![t("ch"), n(8123.0), Arg::Null, t("Timeout=0")],
            vec![t("ch"), n(8123.0), Arg::Null, t("Bogus=1")],
            vec![t("ch"), n(8123.0), Arg::Null, t("SSLMode=maybe")],
            vec![t("ch"), n(8123.0), Arg::Null, t("Timeout")],
            vec![t("ch"), n(8123.0), Arg::Null, Arg::Null, Arg::Null],
        ] {
            assert!(open(bad.clone()).is_err(), "{bad:?}");
        }
        assert!(c.handles("ClickHouse.Database") && !c.handles("ClickHouse.Databases"));
        assert_eq!(key(" HTTPS://CH.example.com:8443/ "), "ch.example.com");
        assert_eq!(format!("{:?}", Password::new("secret")), "Password(***)");
    }
}
