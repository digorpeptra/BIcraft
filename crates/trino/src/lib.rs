//! L3: the Starburst (Trino) connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["starburst"]`), it runs the M functions Power BI Desktop
//! writes for Starburst Enterprise, `StarburstPresto.Contents(Host, Port, options?)` (Microsoft
//! Learn, *Starburst* connector) and `StarburstAad.Contents(Host, Port, options?)` (*Starburst
//! secured by Entra ID*; options `Catalog`, `Role`, `UseSystemProxy`, `ExtraConnectionString`
//! for both), over Trino's HTTP client protocol ([`client`]), HTTPS unless the caller turns
//! encryption off, signing in with a user name and password (basic authentication) or a user
//! name alone, and for `StarburstAad.Contents` with a Microsoft Entra access token or other JWT
//! (`Authorization: Bearer`) when the caller has one for the host ([`TokenProvider`]). `Role`
//! runs `SET ROLE` first and sends back the role the coordinator names (`X-Trino-Set-Role`) as
//! `X-Trino-Role`:
//!
//! - navigation: the catalogs (`Kind = "Database"`), their schemas (`"Schema"`), then their
//!   tables and views (`"Table"`, `"View"`), by `Name` and `Kind`; with a `Catalog` option, that
//!   catalog alone;
//! - the folded query of a table ([`bicraft_data::connect::RemoteQuery`]: columns, row filter,
//!   sort, row limit, grouping, left joins) as one `SELECT` in Trino's SQL ([`sql`]);
//! - Trino's types mapped to M types ([`types`]); query errors become catchable
//!   `DataSource.Error`s (`Starburst: TABLE_NOT_FOUND: …`), a refused sign-in a credentials error.
//!
//! The pages are read as they arrive, each bounded in time, bytes and rows. The protocol is
//! implemented from Trino's public documentation, tested against the fake server of [`fake`]
//! and, when one is named, against a real Trino (`tests/fake_trino/real_server.rs`). See
//! `docs/formats/trino.md`.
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
    Arg, Chunks, ConnectError, ConnectErrorKind, Connector, NavEntry, RemoteColumn, RemoteQuery, RemoteRows,
    RemoteType, RemoteValue, Source,
};
use bicraft_data::told::{Asks, Told};

pub use client::SOURCE;
pub use reply::read_answer;

/// The environment variables the engine's default credential provider and [`Settings::from_env`]
/// read.
pub const USER_ENV: &str = "BICRAFT_STARBURST_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_STARBURST_PASSWORD";
pub const CA_FILE_ENV: &str = "BICRAFT_STARBURST_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_STARBURST_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_STARBURST_ENCRYPT";

/// The M function this connector runs.
pub const FUNCTION: &str = "StarburstPresto.Contents";
/// The M function of *Starburst secured by Entra ID* (Microsoft Learn), which also takes an
/// access token.
pub const AAD_FUNCTION: &str = "StarburstAad.Contents";

/// Longest access token accepted (bytes).
const MAX_TOKEN: usize = 16 * 1024;

/// An access token (a Microsoft Entra token or another JWT the coordinator accepts). Its `Debug`
/// output hides it; it has no `Display`.
#[derive(Clone)]
pub struct Token(Arc<str>);

impl Token {
    /// A token: 1 to 16 KiB of visible ASCII (it travels in an HTTP header).
    pub fn new(text: &str) -> Result<Self, String> {
        let t = text.trim();
        if t.is_empty() || t.len() > MAX_TOKEN || !t.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(format!(
                "a Starburst access token is 1 to {MAX_TOKEN} visible ASCII characters"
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

/// The access token of a host for `StarburstAad.Contents`, asked with the host when the first
/// statement runs: `None` when the caller has none (the user name and password are used),
/// `Some(Err)` when it has one it cannot give (an expired sign-in), shown to the user.
pub type TokenProvider = Arc<dyn Fn(&str) -> Option<Result<Token, String>> + Send + Sync>;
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

/// A Trino user name and its password (empty: the user name alone, for a coordinator without
/// password authentication).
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
    /// Longest time one statement may take, from its `POST` to the last byte of its last page.
    pub command_timeout: Duration,
    /// Connect over HTTPS (the default); false connects over plain HTTP, unless the options'
    /// `SSL=1` asks for TLS.
    pub encrypt: bool,
    /// Accept any server certificate (still encrypted, but not authenticated); the options'
    /// `AllowSelfSignedServerCert=1` sets it for one query.
    pub trust_server_certificate: bool,
    /// Trusted CA certificates (DER) in place of the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest answer read, all pages together (bytes).
    pub max_response_bytes: u64,
    /// Send a password over plain HTTP. Off by default and read from no environment variable:
    /// Trino accepts passwords only over HTTPS; the tests against the plain-HTTP fake server
    /// set it.
    pub password_over_http: bool,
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
            password_over_http: false,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_STARBURST_CA_FILE` (a PEM file of CA certificates),
    /// `BICRAFT_STARBURST_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and `BICRAFT_STARBURST_ENCRYPT`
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

/// The host of the host argument: a DNS name or an address, without `http://` or `https://`
/// and without a path; a `:port` is dropped (the port is the function's second argument).
pub fn host(text: &str) -> Result<String, String> {
    host_port(text, DEFAULT_PORT).map(|(h, _)| h)
}

/// The Get data entry's default port: HTTPS's (Learn's example uses 443).
pub const DEFAULT_PORT: u16 = 443;

/// The host of a server text as [`host`] reads it, and its `:port` (`default_port` when none).
pub fn host_port(text: &str, default_port: u16) -> Result<(String, u16), String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let t = if lower.starts_with("https://") || lower.starts_with("http://") {
        t.split_once("://").map_or(t, |(_, r)| r)
    } else {
        t
    };
    bicraft_data::wire::host_port(t.trim_end_matches('/'), "Starburst", default_port)
}

/// The port argument: a whole number from 1 to 65535.
fn port(function: &str, v: Option<&Arg>) -> Result<u16, ConnectError> {
    match v {
        Some(Arg::Number(n)) if n.fract() == 0.0 && (1.0..=65535.0).contains(n) => Ok(*n as u16),
        _ => Err(unsupported(format!(
            "{function}: the port must be a whole number from 1 to 65535 (443 for HTTPS)"
        ))),
    }
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// What the options record asks for.
#[derive(Default)]
struct Options {
    catalog: Option<String>,
    role: Option<String>,
    tls: Option<bool>,
    trust: Option<bool>,
}

/// Longest role name accepted (characters).
const MAX_ROLE: usize = 255;

/// A text option, `null` read as empty.
fn text_option<'a>(function: &str, name: &str, v: &'a Arg) -> Result<&'a str, ConnectError> {
    match v {
        Arg::Text(t) => Ok(t.trim()),
        Arg::Null => Ok(""),
        _ => Err(unsupported(format!("{function}: {name} must be text"))),
    }
}

/// One `Key=Value` pair of `ExtraConnectionString` (the Starburst ODBC driver's properties).
fn extra(function: &str, key: &str, value: &str, o: &mut Options) -> Result<(), ConnectError> {
    let flag = |v: &str| match v.trim() {
        "1" => Ok(true),
        "0" => Ok(false),
        _ => Err(unsupported(format!(
            "{function}: {key} in ExtraConnectionString must be 0 or 1"
        ))),
    };
    match key.trim().to_ascii_lowercase().as_str() {
        "allowselfsignedservercert" => o.trust = Some(flag(value)?),
        "ssl" => o.tls = Some(flag(value)?),
        // rustls negotiates TLS 1.2 or 1.3: any minimum up to 1.2 holds
        "min_tls" => match value.trim() {
            "1.0" | "1.1" | "1.2" => {}
            other => {
                return Err(unsupported(format!(
                    "{function}: Min_TLS={other} is not supported by bicraft (1.0, 1.1 or 1.2)"
                )));
            }
        },
        _ => {
            return Err(unsupported(format!(
                "{function}: `{}` in ExtraConnectionString is not supported by bicraft \
                 (AllowSelfSignedServerCert, SSL, Min_TLS)",
                key.trim()
            )));
        }
    }
    Ok(())
}

/// One field of the options record.
fn option(function: &str, name: &str, v: &Arg, o: &mut Options) -> Result<(), ConnectError> {
    match name.to_ascii_lowercase().as_str() {
        "catalog" => {
            let c = text_option(function, name, v)?;
            o.catalog = (!c.is_empty()).then(|| c.to_string());
        }
        // Learn: "Enter the system role", set with `SET ROLE` before the first statement
        "role" => {
            let r = text_option(function, name, v)?;
            if r.chars().count() > MAX_ROLE || r.chars().any(char::is_control) {
                return Err(unsupported(format!(
                    "{function}: the Role is a role name of at most {MAX_ROLE} characters"
                )));
            }
            o.role = (!r.is_empty()).then(|| r.to_string());
        }
        "usesystemproxy" => {
            let on = match v {
                Arg::Logical(b) => *b,
                _ => text_option(function, name, v)?.eq_ignore_ascii_case("yes"),
            };
            if on {
                return Err(unsupported(format!(
                    "{function}: UseSystemProxy is not supported by bicraft (it connects directly)"
                )));
            }
        }
        "extraconnectionstring" => {
            for pair in text_option(function, name, v)?
                .split(';')
                .filter(|p| !p.trim().is_empty())
            {
                let (k, val) = pair.split_once('=').ok_or_else(|| {
                    unsupported(format!(
                        "{function}: `{}` in ExtraConnectionString has no value",
                        pair.trim()
                    ))
                })?;
                extra(function, k, val, o)?;
            }
        }
        _ => {
            return Err(unsupported(format!(
                "{function}: option `{name}` is not supported by bicraft (Catalog, Role, \
                 UseSystemProxy, ExtraConnectionString)"
            )));
        }
    }
    Ok(())
}

/// The Starburst connector ([`Connector`] named `starburst`).
pub struct StarburstConnector {
    credentials: CredentialProvider,
    tokens: Option<TokenProvider>,
    settings: Settings,
    told: Option<Told>,
}

impl StarburstConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            tokens: None,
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

    /// The access tokens `StarburstAad.Contents` signs in with (none: user names and passwords
    /// only).
    pub fn with_tokens(mut self, tokens: TokenProvider) -> Self {
        self.tokens = Some(tokens);
        self
    }
}

impl Connector for StarburstConnector {
    fn name(&self) -> &'static str {
        "starburst"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION || function == AAD_FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let host = match args.first() {
            Some(Arg::Text(t)) => host(t).map_err(unsupported)?,
            _ => return Err(unsupported(format!("{function}: the host must be text"))),
        };
        let port = port(function, args.get(1))?;
        if args.len() > 3 {
            return Err(unsupported(format!("{function} takes at most 3 arguments")));
        }
        let mut o = Options::default();
        match args.get(2) {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                for (name, v) in fields {
                    option(function, name, v, &mut o)?;
                }
            }
            Some(_) => {
                return Err(unsupported(format!("{function}: the options must be a record")));
            }
        }
        let mut settings = self.settings.clone();
        if let Some(t) = o.trust {
            settings.trust_server_certificate = t;
        }
        let tls = o.tls.unwrap_or(settings.encrypt);
        let client = client::Client::new(&host, port, tls, o.catalog.clone(), &settings)?;
        let tokens = if function == AAD_FUNCTION {
            self.tokens.clone()
        } else {
            None
        };
        Ok(Box::new(TrinoSource {
            client: Arc::new(client),
            host,
            catalog: o.catalog,
            role: o.role,
            role_header: None,
            credentials: Arc::clone(&self.credentials),
            tokens,
            credential: None,
            listings: HashMap::new(),
            tables: HashMap::new(),
            told: self.told.as_ref().map(|t| t.of_call(function, args)),
        }))
    }
}

/// The navigation tree and queries of one connector call.
struct TrinoSource {
    client: Arc<client::Client>,
    host: String,
    /// The `Catalog` option: navigation shows it alone.
    catalog: Option<String>,
    /// The `Role` option, set with `SET ROLE` before the first statement.
    role: Option<String>,
    /// What the coordinator answered to `SET ROLE` (`X-Trino-Set-Role`), sent back with every
    /// later statement as `X-Trino-Role`.
    role_header: Option<String>,
    credentials: CredentialProvider,
    /// `StarburstAad.Contents`' access tokens (none for `StarburstPresto.Contents`).
    tokens: Option<TokenProvider>,
    credential: Option<client::Auth>,
    listings: HashMap<Vec<String>, Vec<NavEntry>>,
    /// Columns of a table by its quoted name.
    tables: HashMap<String, Vec<RemoteColumn>>,
    /// What the server said to the other sources of the question ([`TrinoSource::shared`]).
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

impl TrinoSource {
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
        told.ask(&c.account(), what, || ask(self))
    }

    /// How the statements sign in: an access token when the caller has one for the host
    /// (`StarburstAad.Contents` only), else the user name and password. With the `Role` option,
    /// `SET ROLE` runs first, once.
    fn credential(&mut self) -> Result<client::Auth, ConnectError> {
        if let Some(c) = &self.credential {
            return Ok(c.clone());
        }
        let token = match &self.tokens {
            Some(t) => t(&self.host)
                .transpose()
                .map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?,
            None => None,
        };
        let c = match token {
            Some(t) => client::Auth::Bearer(t),
            None => client::Auth::Basic(
                (self.credentials)(&self.host)
                    .map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?,
            ),
        };
        if let Some(role) = &self.role {
            let statement = format!("SET ROLE {}", sql::ident(role));
            let (_, set) = self.client.run(&c, None, &statement, 0, &mut |_, _| Ok(()))?;
            self.role_header = Some(set.ok_or_else(|| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    "Starburst: the coordinator did not name the role it set (X-Trino-Set-Role)",
                )
            })?);
        }
        self.credential = Some(c.clone());
        Ok(c)
    }

    /// Runs `statement`: its columns and rows, at most `max_rows`.
    fn run(&mut self, statement: &str, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let c = self.credential()?;
        let mut rows = Vec::new();
        let (columns, _) = self.client.run(
            &c,
            self.role_header.as_deref(),
            statement,
            max_rows,
            &mut |_, r| {
                rows.push(r);
                Ok(())
            },
        )?;
        Ok(RemoteRows { columns, rows })
    }

    /// The table at `path` (`[catalog, schema, table]`): its names and its quoted name.
    fn table<'p>(&self, path: &'p [String]) -> Result<([&'p str; 3], String), ConnectError> {
        match path {
            [c, s, t] => Ok(([c, s, t], sql::path(&[c, s, t]))),
            _ => Err(unsupported("a Starburst table is catalog.schema.table")),
        }
    }

    fn table_columns(&mut self, names: [&str; 3], quoted: &str) -> Result<Vec<RemoteColumn>, ConnectError> {
        if let Some(c) = self.tables.get(quoted) {
            return Ok(c.clone());
        }
        let cols = self.shared(&format!("columns of {quoted}"), |s| s.ask_columns(names, quoted))?;
        self.tables.insert(quoted.to_string(), cols.clone());
        Ok(cols)
    }

    /// [`Self::table_columns`], asked of the coordinator.
    fn ask_columns(&mut self, names: [&str; 3], quoted: &str) -> Result<Vec<RemoteColumn>, ConnectError> {
        let [catalog, schema, table] = names;
        let statement = sql::columns(catalog, schema, table).map_err(unsupported)?;
        let rows = self.run(&statement, reply::MAX_COLUMNS)?.rows;
        let cols: Vec<RemoteColumn> = rows
            .iter()
            .filter_map(|r| Some(types::column(&text_at(r, 0)?, &text_at(r, 1)?)))
            .collect();
        if cols.is_empty() {
            return Err(ConnectError::new(
                ConnectErrorKind::DataSource,
                format!("Starburst: the table {quoted} has no columns or does not exist"),
            ));
        }
        Ok(cols)
    }

    /// The statement of a folded query, with the tables it joins.
    fn select(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        let (names, name) = self.table(&q.table)?;
        let cols = self.table_columns(names, &name)?;
        let mut joined = Vec::with_capacity(q.joins.len());
        for j in &q.joins {
            let (names, n) = self.table(&j.table)?;
            let c = self.table_columns(names, &n)?;
            joined.push((n, c));
        }
        sql::select(q, &name, &cols, &joined).map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))
    }

    /// What is at `path`, asked of the server.
    fn ask_list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(match path {
            [] => match &self.catalog {
                Some(c) => vec![entry(c.clone(), "Database", false)],
                None => self
                    .run(sql::CATALOGS, MAX_LISTING)?
                    .rows
                    .iter()
                    .filter_map(|r| text_at(r, 0))
                    .map(|n| entry(n, "Database", false))
                    .collect(),
            },
            [catalog] => {
                let statement = sql::schemas(catalog).map_err(unsupported)?;
                self.run(&statement, MAX_LISTING)?
                    .rows
                    .iter()
                    .filter_map(|r| text_at(r, 0))
                    .map(|n| entry(n, "Schema", false))
                    .collect()
            }
            [catalog, schema] => {
                let statement = sql::tables(catalog, schema).map_err(unsupported)?;
                self.run(&statement, MAX_LISTING)?
                    .rows
                    .iter()
                    .filter_map(|r| {
                        let name = text_at(r, 0)?;
                        let ty = text_at(r, 1).unwrap_or_default();
                        Some(entry(
                            name,
                            if sql::is_view(&ty) { "View" } else { "Table" },
                            true,
                        ))
                    })
                    .collect()
            }
            _ => {
                return Err(unsupported(
                    "Starburst navigation goes three levels deep (catalog, schema, table)",
                ));
            }
        })
    }
}

impl Source for TrinoSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(match (path.len(), kind) {
            (0, Some("Database")) if self.catalog.as_ref().is_none_or(|c| c == name) => {
                Some(entry(name.to_string(), "Database", false))
            }
            (1, Some("Schema")) => Some(entry(name.to_string(), "Schema", false)),
            (2, Some(k @ ("Table" | "View"))) => Some(entry(name.to_string(), k, true)),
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

    fn may_hold_binary(&self) -> bool {
        true
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let (names, name) = self.table(path)?;
        self.table_columns(names, &name)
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
        let r = self.client.run(
            &c,
            self.role_header.as_deref(),
            &text,
            max_rows,
            &mut |cols, row| chunks.row(cols, row),
        );
        chunks.finish(r?.0)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        self.select(q).map(Some)
    }

    fn folds_sort(&self) -> bool {
        true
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

    /// Not two `double` keys: Trino matches no `NaN` with another, which the evaluator does.
    fn joins_types(&self, a: RemoteType, b: RemoteType) -> bool {
        (a, b) != (RemoteType::Double, RemoteType::Double)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_and_options_are_checked() {
        let c = StarburstConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let open = |args: Vec<Arg>| c.open(FUNCTION, &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        let n = |x: f64| Arg::Number(x);
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert!(open(vec![t("sb.example.com"), n(443.0)]).is_ok());
        assert!(open(vec![t("https://sb.example.com/"), n(8443.0), Arg::Null]).is_ok());
        assert!(
            open(vec![
                t("sb"),
                n(443.0),
                rec(vec![
                    ("Catalog", t("tpch")),
                    ("Role", t("")),
                    ("UseSystemProxy", t("No")),
                    (
                        "ExtraConnectionString",
                        t("AllowSelfSignedServerCert=1;Min_TLS=1.2;SSL=1")
                    ),
                ])
            ])
            .is_ok()
        );
        for bad in [
            vec![t("sb")],
            vec![t("sb"), t("443")],
            vec![t("sb"), n(0.0)],
            vec![t("sb"), n(70000.0)],
            vec![t("a b"), n(443.0)],
            vec![t("sb"), n(443.0), t("Catalog=x")],
            vec![t("sb"), n(443.0), rec(vec![("Role", t("bad\u{0}role"))])],
            vec![t("sb"), n(443.0), rec(vec![("UseSystemProxy", t("Yes"))])],
            vec![t("sb"), n(443.0), rec(vec![("Bogus", t("1"))])],
            vec![t("sb"), n(443.0), rec(vec![("Catalog", n(1.0))])],
            vec![
                t("sb"),
                n(443.0),
                rec(vec![("ExtraConnectionString", t("Min_TLS=1.3"))]),
            ],
            vec![t("sb"), n(443.0), rec(vec![("ExtraConnectionString", t("SSL"))])],
            vec![
                t("sb"),
                n(443.0),
                rec(vec![("ExtraConnectionString", t("Foo=1"))]),
            ],
            vec![t("sb"), n(443.0), Arg::Null, Arg::Null],
        ] {
            assert!(open(bad.clone()).is_err(), "{bad:?}");
        }
        assert!(c.handles(FUNCTION) && c.handles(AAD_FUNCTION) && !c.handles("Starburst.Contents"));
        assert!(Token::new("a b").is_err() && Token::new("").is_err());
        assert_eq!(format!("{:?}", Token::new("eyJhbGciOi").unwrap()), "Token(***)");
        assert_eq!(key(" HTTPS://SB.example.com:443/ "), "sb.example.com");
        assert_eq!(format!("{:?}", Password::new("secret")), "Password(***)");
    }
}
