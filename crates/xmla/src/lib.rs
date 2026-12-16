//! L3: the Analysis Services connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["analysisservices"]`), it runs the M functions Power BI Desktop
//! writes for SQL Server Analysis Services (Microsoft Learn, `AnalysisServices.Database` and
//! `AnalysisServices.Databases`) in import mode, over XML for Analysis ([MS-SSAS]) sent over
//! HTTP(S) to the endpoint of `msmdpump.dll` (Microsoft Learn, *Configure HTTP access to
//! Analysis Services on IIS*) ([`client`]):
//!
//! - `AnalysisServices.Databases(server)`: the server's databases (a `Discover` of
//!   `DBSCHEMA_CATALOGS`), by `Name`;
//! - `AnalysisServices.Database(server, database, [Query = "…"])`: the rowset of the DAX or MDX
//!   statement (an `Execute`), typed from the rowset's schema ([`answer`]); nothing folds into it.
//!
//! A database's cubes and the cube functions the Navigator writes (`Cube.Transform`, …) are not
//! run: `AnalysisServices.Database` without `Query`, and opening a database of the listing, are
//! refused with that reason. `asazure://` (Azure Analysis Services) and `powerbi://` servers are
//! refused too (Microsoft documents no HTTPS endpoint for their XMLA requests), as is a bare
//! server name (Analysis Services' own TCP protocol and Windows sign-in, which bicraft has not).
//!
//! The credential (Basic, a Microsoft Entra access token, or anonymous) comes from the caller
//! (this crate never signs in by itself) and goes over HTTPS only. Answers are bounded in time,
//! bytes, XML nodes, columns and rows. No real server has been reached yet: the protocol is
//! implemented from [MS-SSAS] and tested against the fake endpoint of [`fake`]. See
//! `docs/formats/xmla.md`.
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

pub mod answer;
mod client;
pub mod soap;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, NavEntry, RemoteColumn, RemoteQuery, RemoteRows,
    RemoteValue, Source,
};

pub use answer::read_answer;

/// The environment variables the engine's default credential provider and
/// [`Settings::from_env`] read.
pub const USER_ENV: &str = "BICRAFT_ANALYSISSERVICES_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_ANALYSISSERVICES_PASSWORD";
pub const TOKEN_ENV: &str = "BICRAFT_ANALYSISSERVICES_TOKEN";
pub const CA_FILE_ENV: &str = "BICRAFT_ANALYSISSERVICES_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_ANALYSISSERVICES_TRUST_SERVER_CERTIFICATE";

/// The M functions this connector runs.
pub const FUNCTIONS: [&str; 2] = ["AnalysisServices.Database", "AnalysisServices.Databases"];

/// Longest token or password accepted, in bytes.
const MAX_SECRET: usize = 16 * 1024;

/// A password or a Microsoft Entra access token. Its `Debug` output hides it; it has no
/// `Display`.
#[derive(Clone)]
pub struct Secret(Arc<str>);

impl Secret {
    /// A password as typed: at most 16 KiB, no control character (it travels in an HTTP
    /// header).
    pub fn password(text: &str) -> Result<Self, String> {
        if text.len() > MAX_SECRET || text.chars().any(char::is_control) {
            return Err(format!(
                "an Analysis Services password is at most {MAX_SECRET} bytes without control characters"
            ));
        }
        Ok(Self(text.into()))
    }

    /// A token as typed: trimmed, 1 to 16 KiB of visible ASCII.
    pub fn token(text: &str) -> Result<Self, String> {
        let t = text.trim();
        if t.is_empty() || t.len() > MAX_SECRET || !t.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(format!(
                "an Analysis Services access token is 1 to {MAX_SECRET} visible ASCII characters"
            ));
        }
        Ok(Self(t.into()))
    }

    fn text(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// How the connector signs in to an endpoint.
#[derive(Debug, Clone)]
pub enum Credential {
    /// No `Authorization` header: an endpoint IIS lets in anonymously.
    Anonymous,
    /// HTTP Basic: a user name (without `:`) and its password.
    Basic { user: String, password: Secret },
    /// A Microsoft Entra access token, sent as a bearer token.
    Token(Secret),
}

impl Credential {
    /// Basic sign-in with `user` (1 to 255 characters, no `:` or control character).
    pub fn basic(user: &str, password: &str) -> Result<Self, String> {
        if user.trim().is_empty()
            || user.chars().count() > 255
            || user.contains(':')
            || user.chars().any(char::is_control)
        {
            return Err("an Analysis Services user name is 1 to 255 characters, without `:`".into());
        }
        Ok(Credential::Basic {
            user: user.to_string(),
            password: Secret::password(password)?,
        })
    }

    /// The name Data source settings show for it.
    pub fn kind(&self) -> &'static str {
        match self {
            Credential::Anonymous => "anonymous",
            Credential::Basic { .. } => "basic",
            Credential::Token(_) => "token",
        }
    }
}

/// Where the credential of an endpoint comes from, asked with the endpoint's [`key`] when the
/// first request runs (`Err`: why there is none, shown to the user).
pub type CredentialProvider = Arc<dyn Fn(&str) -> Result<Credential, String> + Send + Sync>;

/// How the connector connects.
#[derive(Debug, Clone)]
pub struct Settings {
    pub connect_timeout: Duration,
    /// Longest time one request may take, its whole answer read (the `CommandTimeout` option
    /// overrides it, and is also sent as the request's `Timeout` property).
    pub command_timeout: Duration,
    /// Reach `https://` endpoints over HTTPS (the default); false sends their requests over plain
    /// HTTP (tests only).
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
            max_response_bytes: 256 << 20,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_ANALYSISSERVICES_CA_FILE` (a PEM file of CA certificates) and
    /// `BICRAFT_ANALYSISSERVICES_TRUST_SERVER_CERTIFICATE` (`1`/`true`) applied.
    pub fn from_env() -> Result<Self, String> {
        let mut s = Self::default();
        if let Ok(v) = bicraft_env::var(TRUST_ENV) {
            s.trust_server_certificate = bicraft_data::wire::flag(&v).unwrap_or(false);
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

/// An XML for Analysis endpoint: `http(s)://host[:port]/path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// `https`.
    pub tls: bool,
    /// In lower case, without brackets.
    pub host: String,
    pub port: u16,
    /// From its leading `/`, as written.
    pub path: String,
}

impl Endpoint {
    /// Its URL, over HTTPS when `tls`.
    pub fn url(&self, tls: bool) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        format!(
            "{}://{host}:{}{}",
            if tls { "https" } else { "http" },
            self.port,
            self.path
        )
    }
}

/// The endpoint a server argument names: the URL of `msmdpump.dll` (Learn's
/// `https://<server>/olap/msmdpump.dll`); `asazure://`, `powerbi://` and bare server names are
/// refused with the reason.
pub fn endpoint(text: &str) -> Result<Endpoint, String> {
    let t = text.trim();
    let shown: String = t.chars().take(80).collect();
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("asazure://") {
        return Err(format!(
            "`{shown}`: Azure Analysis Services is not supported by bicraft: Microsoft documents no HTTPS \
             endpoint for its XML for Analysis requests (bicraft reaches Analysis Services through the URL of \
             msmdpump.dll only)"
        ));
    }
    if lower.starts_with("powerbi://") {
        return Err(format!(
            "`{shown}`: Power BI's XMLA endpoint is not supported by bicraft: Microsoft documents no HTTPS \
             endpoint for its XML for Analysis requests"
        ));
    }
    let (tls, rest) = if let Some(r) = lower.strip_prefix("https://") {
        (true, t.get(t.len() - r.len()..).unwrap_or(r))
    } else if let Some(r) = lower.strip_prefix("http://") {
        (false, t.get(t.len() - r.len()..).unwrap_or(r))
    } else {
        return Err(format!(
            "`{shown}`: bicraft reaches Analysis Services over HTTP(S) only, through the URL of msmdpump.dll \
             (https://<server>/olap/msmdpump.dll); a server name needs Analysis Services' own TCP protocol and \
             Windows sign-in, which bicraft does not have"
        ));
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (rest.get(..i).unwrap_or(rest), rest.get(i..).unwrap_or("")),
        None => (rest, ""),
    };
    let bad_path = path.len() < 2
        || path.len() > 2048
        || path.contains(['?', '#', '\\'])
        || path.chars().any(|c| c.is_whitespace() || c.is_control());
    if authority.contains('@') || bad_path {
        return Err(format!(
            "`{shown}` is not the URL of an Analysis Services HTTP endpoint (https://<server>/olap/msmdpump.dll)"
        ));
    }
    let (host, port) = bicraft_data::wire::host_port(authority, answer::PRODUCT, if tls { 443 } else { 80 })?;
    Ok(Endpoint {
        tls,
        host,
        port,
        path: path.to_string(),
    })
}

/// The name credentials and privacy levels key an endpoint by: its URL with the scheme and host
/// in lower case, the port only when it is not the scheme's, the path as written without a
/// trailing `/`.
pub fn key(text: &str) -> String {
    match endpoint(text) {
        Ok(e) => {
            let default = if e.tls { 443 } else { 80 };
            let host = if e.host.contains(':') {
                format!("[{}]", e.host)
            } else {
                e.host
            };
            let port = if e.port == default {
                String::new()
            } else {
                format!(":{}", e.port)
            };
            format!(
                "{}://{host}{port}{}",
                if e.tls { "https" } else { "http" },
                e.path.trim_end_matches('/')
            )
        }
        Err(_) => text.trim().to_ascii_lowercase(),
    }
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// What the options record of a connector call sets.
#[derive(Default)]
struct Options {
    query: Option<String>,
    command_timeout: Option<Duration>,
    connect_timeout: Option<Duration>,
}

/// The options record (Learn's `Query`, `TypedMeasureColumns`, `Culture`, `CommandTimeout`,
/// `ConnectionTimeout`, `SubQueries`, `Implementation`).
fn options(function: &str, v: Option<&Arg>) -> Result<Options, ConnectError> {
    let mut o = Options::default();
    let fields = match v {
        None | Some(Arg::Null) => return Ok(o),
        Some(Arg::Record(f)) => f,
        Some(_) => return Err(unsupported(format!("{function}: the options must be a record"))),
    };
    for (name, v) in fields {
        if matches!(v, Arg::Null) {
            continue;
        }
        match name.as_str() {
            "Query" if function == "AnalysisServices.Database" => match v {
                Arg::Text(t) if t.len() <= 1 << 20 => {
                    if !t.trim().is_empty() {
                        o.query = Some(t.clone());
                    }
                }
                _ => {
                    return Err(unsupported(format!(
                        "{function}: Query must be text (an MDX or DAX statement of at most 1 MiB)"
                    )));
                }
            },
            // the rowset's schema types every column of a statement's answer
            "TypedMeasureColumns" => match v {
                Arg::Logical(_) => {}
                _ => {
                    return Err(unsupported(format!(
                        "{function}: TypedMeasureColumns must be true or false"
                    )));
                }
            },
            "CommandTimeout" => o.command_timeout = Some(bicraft_data::wire::duration(function, name, v)?),
            "ConnectionTimeout" => o.connect_timeout = Some(bicraft_data::wire::duration(function, name, v)?),
            // 2 is the default (Learn): calculated members are allowed in subselects and subcubes
            "SubQueries" => match v {
                Arg::Number(n) if *n == 2.0 => {}
                Arg::Number(n) if *n == 0.0 || *n == 1.0 => {
                    return Err(unsupported(format!(
                        "{function}: SubQueries = {n} is not supported by bicraft (only the default, 2)"
                    )));
                }
                _ => return Err(unsupported(format!("{function}: SubQueries must be 0, 1 or 2"))),
            },
            // the client library Desktop uses: bicraft has its own
            "Implementation" => match v {
                Arg::Text(_) => {}
                _ => return Err(unsupported(format!("{function}: Implementation must be text"))),
            },
            "Culture" => {
                return Err(unsupported(format!(
                    "{function}: Culture is not supported by bicraft (the server's own locale applies)"
                )));
            }
            _ => {
                return Err(unsupported(format!(
                    "{function}: option `{name}` is not supported by bicraft (Query, TypedMeasureColumns, \
                     CommandTimeout, ConnectionTimeout, SubQueries, Implementation)"
                )));
            }
        }
    }
    Ok(o)
}

/// Why a database's cubes are not listed.
const CUBES: &str = "listing an Analysis Services database's cubes, and the cube functions the Navigator \
                     writes (Cube.Transform, Cube.AddAndExpandDimensionColumn, …), are not supported by bicraft yet: \
                     give an MDX or DAX statement, AnalysisServices.Database(server, database, [Query = \"…\"])";

/// The Analysis Services connector ([`Connector`] named `analysisservices`).
pub struct XmlaConnector {
    credentials: CredentialProvider,
    settings: Settings,
}

impl XmlaConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
        }
    }
}

impl Connector for XmlaConnector {
    fn name(&self) -> &'static str {
        "analysisservices"
    }

    fn handles(&self, function: &str) -> bool {
        FUNCTIONS.contains(&function)
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let text = match args.first() {
            Some(Arg::Text(t)) => t,
            _ => return Err(unsupported(format!("{function}: the server must be text"))),
        };
        let ep = endpoint(text).map_err(unsupported)?;
        let databases = function == "AnalysisServices.Databases";
        let (database, opts) = if databases {
            if args.len() > 2 {
                return Err(unsupported(format!("{function} takes at most 2 arguments")));
            }
            (None, options(function, args.get(1))?)
        } else {
            if args.len() > 3 {
                return Err(unsupported(format!("{function} takes at most 3 arguments")));
            }
            let database = match args.get(1) {
                Some(Arg::Text(d)) if !d.trim().is_empty() && d.len() <= 1024 => d.clone(),
                _ => {
                    return Err(unsupported(format!(
                        "{function}: the database must be text (its name)"
                    )));
                }
            };
            let opts = options(function, args.get(2))?;
            if opts.query.is_none() {
                return Err(unsupported(format!("{function}: {CUBES}")));
            }
            (Some(database), opts)
        };
        let mut settings = self.settings.clone();
        if let Some(t) = opts.command_timeout {
            settings.command_timeout = t;
        }
        if let Some(t) = opts.connect_timeout {
            settings.connect_timeout = t;
        }
        // a credential never travels in clear text
        let plain = !ep.tls;
        let timeout = opts.command_timeout.map(|d| d.as_secs().to_string());
        Ok(Box::new(XmlaSource {
            client: client::Client::new(&ep, &settings),
            key: key(text),
            plain,
            database,
            query: opts.query,
            timeout,
            credentials: Arc::clone(&self.credentials),
            credential: None,
            listing: None,
            columns: None,
        }))
    }
}

/// The databases, or the statement, of one connector call.
struct XmlaSource {
    client: client::Client,
    /// The endpoint's [`key`], which the credential is asked with.
    key: String,
    /// The endpoint is `http://`: only an anonymous request is sent.
    plain: bool,
    database: Option<String>,
    query: Option<String>,
    /// The `Timeout` property, in seconds (`CommandTimeout`).
    timeout: Option<String>,
    credentials: CredentialProvider,
    credential: Option<Credential>,
    listing: Option<Vec<NavEntry>>,
    columns: Option<Vec<RemoteColumn>>,
}

/// Most databases listed.
const MAX_LISTING: usize = 100_000;

impl XmlaSource {
    fn credential(&mut self) -> Result<Credential, ConnectError> {
        if let Some(c) = &self.credential {
            return Ok(c.clone());
        }
        let c =
            (self.credentials)(&self.key).map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?;
        if self.plain && !matches!(c, Credential::Anonymous) {
            return Err(ConnectError::new(
                ConnectErrorKind::Credentials,
                format!(
                    "{}: `{}` is plain HTTP: bicraft sends a password or a token over HTTPS only (use the https:// URL \
                     of msmdpump.dll)",
                    answer::PRODUCT,
                    self.key
                ),
            ));
        }
        self.credential = Some(c.clone());
        Ok(c)
    }

    fn props(&self) -> Vec<(&str, &str)> {
        match &self.timeout {
            Some(t) => vec![("Timeout", t.as_str())],
            None => Vec::new(),
        }
    }

    /// Runs the statement: its columns only (`schema_only`) or its rows too.
    fn run(&mut self, schema_only: bool, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let (Some(db), Some(q)) = (&self.database, &self.query) else {
            return Err(unsupported(CUBES));
        };
        let body = soap::execute(q, db, schema_only, &self.props()).map_err(unsupported)?;
        let c = self.credential()?;
        let rows = self.client.call(&c, "Execute", body, max_rows)?;
        if rows.columns.is_empty() {
            return Err(ConnectError::new(
                ConnectErrorKind::DataSource,
                format!("{}: the statement returned no rowset", answer::PRODUCT),
            ));
        }
        Ok(rows)
    }
}

impl Source for XmlaSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(match (self.query.is_some(), path) {
            (false, []) if matches!(kind, None | Some("Database")) => Some(NavEntry {
                name: name.to_string(),
                kind: "Database".into(),
                leaf: false,
                fields: Vec::new(),
            }),
            _ => None,
        })
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if !path.is_empty() || self.query.is_some() {
            return Err(unsupported(CUBES));
        }
        if let Some(l) = &self.listing {
            return Ok(l.clone());
        }
        let body = soap::discover("DBSCHEMA_CATALOGS", &self.props()).map_err(unsupported)?;
        let c = self.credential()?;
        let rows = self.client.call(&c, "Discover", body, MAX_LISTING)?;
        let Some(i) = rows.columns.iter().position(|c| c.name == "CATALOG_NAME") else {
            return Err(bicraft_data::wire::protocol(
                answer::PRODUCT,
                "the catalog listing has no CATALOG_NAME column",
            ));
        };
        let out: Vec<NavEntry> = rows
            .rows
            .iter()
            .filter_map(|r| match r.get(i) {
                Some(RemoteValue::Text(t)) if !t.is_empty() => Some(NavEntry {
                    name: t.clone(),
                    kind: "Database".into(),
                    leaf: false,
                    fields: Vec::new(),
                }),
                _ => None,
            })
            .collect();
        self.listing = Some(out.clone());
        Ok(out)
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        if !path.is_empty() {
            return Err(unsupported(CUBES));
        }
        if let Some(c) = &self.columns {
            return Ok(c.clone());
        }
        let c = self.run(true, 0)?.columns;
        self.columns = Some(c.clone());
        Ok(c)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if !q.table.is_empty() {
            return Err(unsupported(CUBES));
        }
        self.run(false, max_rows)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        Ok(if q.table.is_empty() {
            self.query.clone()
        } else {
            None
        })
    }

    fn root_is_table(&self) -> bool {
        self.query.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_and_options_are_checked() {
        let c = XmlaConnector::new(Arc::new(|_| Ok(Credential::Anonymous)), Settings::default());
        let open = |f: &str, args: Vec<Arg>| c.open(f, &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        let db = "AnalysisServices.Database";
        let url = "https://bi.example.com/olap/msmdpump.dll";
        assert!(open("AnalysisServices.Databases", vec![t(url)]).is_ok());
        assert!(
            open(
                db,
                vec![
                    t(url),
                    t("Sales"),
                    rec(vec![
                        ("Query", t("EVALUATE 'T'")),
                        ("TypedMeasureColumns", Arg::Logical(true)),
                        ("CommandTimeout", Arg::Duration(60_000)),
                        ("ConnectionTimeout", Arg::Duration(5_000)),
                        ("SubQueries", Arg::Number(2.0)),
                        ("Implementation", t("2.0")),
                        ("Culture", Arg::Null),
                    ])
                ]
            )
            .is_ok()
        );
        let q = || rec(vec![("Query", t("EVALUATE 'T'"))]);
        for (f, bad) in [
            (db, vec![]),
            (db, vec![t(url)]),
            (db, vec![t(url), t("Sales")]),
            (db, vec![t(url), t("Sales"), rec(vec![])]),
            (db, vec![t(url), Arg::Number(1.0), q()]),
            (
                db,
                vec![t("asazure://westeurope.asazure.windows.net/srv"), t("d"), q()],
            ),
            (
                db,
                vec![t("powerbi://api.powerbi.com/v1.0/myorg/ws"), t("d"), q()],
            ),
            (db, vec![t("localhost"), t("d"), q()]),
            (
                db,
                vec![t("https://u:p@bi.example.com/olap/msmdpump.dll"), t("d"), q()],
            ),
            (db, vec![t("https://bi.example.com"), t("d"), q()]),
            (
                db,
                vec![
                    t(url),
                    t("d"),
                    rec(vec![("Query", t("x")), ("Culture", t("fr-FR"))]),
                ],
            ),
            (
                db,
                vec![
                    t(url),
                    t("d"),
                    rec(vec![("Query", t("x")), ("SubQueries", Arg::Number(1.0))]),
                ],
            ),
            (
                db,
                vec![
                    t(url),
                    t("d"),
                    rec(vec![("Query", t("x")), ("Bogus", Arg::Number(1.0))]),
                ],
            ),
            (
                db,
                vec![
                    t(url),
                    t("d"),
                    rec(vec![("Query", t("x")), ("CommandTimeout", Arg::Number(5.0))]),
                ],
            ),
            (db, vec![t(url), t("d"), q(), Arg::Null]),
            (
                "AnalysisServices.Databases",
                vec![t(url), rec(vec![("Query", t("x"))])],
            ),
            ("AnalysisServices.Databases", vec![t(url), Arg::Null, Arg::Null]),
        ] {
            assert!(open(f, bad.clone()).is_err(), "{f} {bad:?}");
        }
        assert!(c.handles(db) && !c.handles("Cube.Transform"));
        assert_eq!(
            key(" HTTPS://BI.Example.com:443/OLAP/msmdpump.dll/ "),
            "https://bi.example.com/OLAP/msmdpump.dll"
        );
        assert_eq!(key("http://127.0.0.1:8080/x"), "http://127.0.0.1:8080/x");
        assert_eq!(format!("{:?}", Secret::token("secret").unwrap()), "Secret(***)");
        assert!(!format!("{:?}", Credential::basic("u", "hunter2").unwrap()).contains("hunter2"));
        assert!(Credential::basic("a:b", "p").is_err() && Credential::basic("u", "a\nb").is_err());
        assert!(Secret::token("a b").is_err() && Secret::token("").is_err());
    }
}
