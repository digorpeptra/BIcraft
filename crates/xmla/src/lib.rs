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
//!   statement (an `Execute`), typed from the rowset's schema ([`answer`]); nothing folds into it;
//! - `AnalysisServices.Database(server, database)` without `Query`, and a database of the
//!   listing: the database's cubes (`MDSCHEMA_CUBES`), each a table of the cube and its
//!   perspectives, which are cubes ([`Source::folds_cube`]): the evaluator folds the cube functions
//!   that choose a view (`Cube.Transform`, `Cube.AddAndExpandDimensionColumn`,
//!   `Cube.AddMeasureColumn`, `Cube.CollapseAndRemoveColumns`) and a filter on its attribute
//!   columns into one MDX query ([`cube`]).
//!
//! The same client, answer reader and MDX builder run `AtScale.Cubes(server [, options])`
//! (Microsoft Learn, *AtScale cubes*) as a second dialect ([`Dialect::AtScale`],
//! [`XmlaConnector::atscale`], `allow_connectors: ["atscale"]`): the server is AtScale's XMLA
//! endpoint (`https://<host>:10502/xmla/<organization>`), its catalogs (AtScale projects) and their
//! cubes are the navigation, and the schema rowsets are read with the `SELECT … FROM $system.…`
//! statements AtScale documents (its *Data Catalog API*) instead of `Discover`.
//!
//! `asazure://` (Azure Analysis Services) and `powerbi://` servers are refused (Microsoft
//! documents no HTTPS endpoint for their XMLA requests), as is a bare server name (Analysis
//! Services' own TCP protocol and Windows sign-in, which bicraft has not).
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
pub mod cube;
pub mod soap;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, CubeFields, CubeQuery, NavEntry, RemoteColumn,
    RemoteQuery, RemoteRows, RemoteValue, Source,
};

pub use answer::{read_answer, read_mddataset};

/// The environment variables the engine's default credential provider and
/// [`Settings::from_env`] read.
pub const USER_ENV: &str = "BICRAFT_ANALYSISSERVICES_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_ANALYSISSERVICES_PASSWORD";
pub const TOKEN_ENV: &str = "BICRAFT_ANALYSISSERVICES_TOKEN";
pub const CA_FILE_ENV: &str = "BICRAFT_ANALYSISSERVICES_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_ANALYSISSERVICES_TRUST_SERVER_CERTIFICATE";

/// The environment variables of AtScale's credential (the engine's default provider).
pub const ATSCALE_USER_ENV: &str = "BICRAFT_ATSCALE_USER";
pub const ATSCALE_PASSWORD_ENV: &str = "BICRAFT_ATSCALE_PASSWORD";
pub const ATSCALE_TOKEN_ENV: &str = "BICRAFT_ATSCALE_TOKEN";

/// The M functions this connector runs.
pub const FUNCTIONS: [&str; 2] = ["AnalysisServices.Database", "AnalysisServices.Databases"];

/// The M function of the AtScale dialect (Microsoft Learn, *AtScale cubes*).
pub const ATSCALE_FUNCTION: &str = "AtScale.Cubes";

/// The server an XML for Analysis endpoint is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    /// SQL Server Analysis Services through `msmdpump.dll`: schema rowsets by `Discover`.
    AnalysisServices,
    /// AtScale's XMLA endpoint (`/xmla/<organization>`): schema rowsets by the `SELECT … FROM
    /// $system.<rowset>` statements its Data Catalog API documents, in the `Catalog` given.
    AtScale,
}

impl Dialect {
    /// The name its messages start with.
    pub fn product(self) -> &'static str {
        match self {
            Dialect::AnalysisServices => answer::PRODUCT,
            Dialect::AtScale => "AtScale",
        }
    }
}

/// The columns the AtScale dialect selects from a schema rowset (each in the parameter list of
/// AtScale's Data Catalog API page for that rowset); `CUBE_NAME` is how a cube's rows are told
/// apart, since the statements are not restricted to one cube.
fn atscale_columns(request_type: &str) -> Option<&'static str> {
    Some(match request_type {
        "DBSCHEMA_CATALOGS" => "CATALOG_NAME",
        "MDSCHEMA_CUBES" => "CUBE_NAME, CUBE_TYPE, BASE_CUBE_NAME",
        "MDSCHEMA_DIMENSIONS" => "CUBE_NAME, DIMENSION_UNIQUE_NAME, DIMENSION_TYPE",
        "MDSCHEMA_LEVELS" => {
            "CUBE_NAME, DIMENSION_UNIQUE_NAME, HIERARCHY_UNIQUE_NAME, LEVEL_UNIQUE_NAME, LEVEL_TYPE"
        }
        "MDSCHEMA_MEASURES" => "CUBE_NAME, MEASURE_NAME, MEASURE_UNIQUE_NAME, DATA_TYPE",
        _ => return None,
    })
}

/// `rows` without the rows a restriction other than `CATALOG_NAME` (which the `Catalog` property
/// applies) leaves out; a restricted column the rowset lacks is a protocol error.
fn restrict(mut rows: RemoteRows, restrictions: &[(&str, &str)]) -> Result<RemoteRows, ConnectError> {
    for (name, value) in restrictions {
        if *name == "CATALOG_NAME" {
            continue;
        }
        let Some(i) = rows.columns.iter().position(|c| c.name == *name) else {
            return Err(bicraft_data::wire::protocol(
                Dialect::AtScale.product(),
                format!("the schema rowset has no {name} column"),
            ));
        };
        rows.rows
            .retain(|r| matches!(r.get(i), Some(RemoteValue::Text(t)) if t == value));
    }
    Ok(rows)
}

/// The endpoint `AtScale.Cubes`' server names: an `http(s)://` URL with a path (AtScale's
/// `https://<host>:10502/xmla/<organization>`).
pub fn atscale_endpoint(text: &str) -> Result<Endpoint, String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let shown: String = t.chars().take(80).collect();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err(format!(
            "`{shown}` is not the URL of an AtScale XMLA endpoint (https://<host>:10502/xmla/<organization>)"
        ));
    }
    endpoint(t).map_err(|_| {
        format!(
            "`{shown}` is not the URL of an AtScale XMLA endpoint (https://<host>:10502/xmla/<organization>)"
        )
    })
}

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
    typed_measures: bool,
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
        // the options Learn's AtScale cubes page lists
        if function == ATSCALE_FUNCTION
            && !matches!(
                name.as_str(),
                "TypedMeasureColumns" | "CommandTimeout" | "ConnectionTimeout"
            )
        {
            return Err(unsupported(format!(
                "{function}: option `{name}` is not supported by bicraft (TypedMeasureColumns, CommandTimeout, \
                 ConnectionTimeout)"
            )));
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
            // the rowset's schema types every column of a statement's answer; a cube's measure
            // columns by their DATA_TYPE when true
            "TypedMeasureColumns" => match v {
                Arg::Logical(b) => o.typed_measures = *b,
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

/// Why a statement's source has no navigation.
const STATEMENT: &str = "a statement's answer is a table, not a navigation table";

/// Why a cube is not read as a table.
const A_CUBE: &str = "a cube's rows are its views: choose its dimensions and measures with Cube.Transform \
                      (Cube.AddAndExpandDimensionColumn, Cube.AddMeasureColumn)";

/// The Analysis Services connector ([`Connector`] named `analysisservices`), or its AtScale
/// dialect (named `atscale`).
pub struct XmlaConnector {
    credentials: CredentialProvider,
    settings: Settings,
    dialect: Dialect,
}

impl XmlaConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
            dialect: Dialect::AnalysisServices,
        }
    }

    /// The AtScale connector: `AtScale.Cubes` over the same client.
    pub fn atscale(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
            dialect: Dialect::AtScale,
        }
    }
}

impl Connector for XmlaConnector {
    fn name(&self) -> &'static str {
        match self.dialect {
            Dialect::AnalysisServices => "analysisservices",
            Dialect::AtScale => "atscale",
        }
    }

    fn handles(&self, function: &str) -> bool {
        match self.dialect {
            Dialect::AnalysisServices => FUNCTIONS.contains(&function),
            Dialect::AtScale => function == ATSCALE_FUNCTION,
        }
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let text = match args.first() {
            Some(Arg::Text(t)) => t,
            _ => return Err(unsupported(format!("{function}: the server must be text"))),
        };
        if self.dialect == Dialect::AtScale {
            if function != ATSCALE_FUNCTION || args.len() > 2 {
                return Err(unsupported(format!(
                    "{ATSCALE_FUNCTION} takes at most 2 arguments"
                )));
            }
            let ep = atscale_endpoint(text).map_err(unsupported)?;
            let opts = options(function, args.get(1))?;
            return Ok(Box::new(AtScaleSource(self.source(&ep, text, None, opts))));
        }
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
            (Some(database), options(function, args.get(2))?)
        };
        Ok(Box::new(self.source(&ep, text, database, opts)))
    }
}

impl XmlaConnector {
    /// The source of one call to the endpoint `ep` (the server argument `text`).
    fn source(&self, ep: &Endpoint, text: &str, database: Option<String>, opts: Options) -> XmlaSource {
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
        XmlaSource {
            client: client::Client::new(ep, &settings),
            key: key(text),
            plain,
            dialect: self.dialect,
            database,
            query: opts.query,
            typed_measures: opts.typed_measures,
            timeout,
            credentials: Arc::clone(&self.credentials),
            credential: None,
            listing: None,
            columns: None,
            cubes: HashMap::new(),
            metas: HashMap::new(),
        }
    }
}

/// The databases, or the statement, of one connector call.
struct XmlaSource {
    dialect: Dialect,
    client: client::Client,
    /// The endpoint's [`key`], which the credential is asked with.
    key: String,
    /// The endpoint is `http://`: only an anonymous request is sent.
    plain: bool,
    /// `None`: `AnalysisServices.Databases`, whose root lists the databases.
    database: Option<String>,
    query: Option<String>,
    /// A cube's measure columns typed by their `DATA_TYPE` (`TypedMeasureColumns`).
    typed_measures: bool,
    /// The `Timeout` property, in seconds (`CommandTimeout`).
    timeout: Option<String>,
    credentials: CredentialProvider,
    credential: Option<Credential>,
    listing: Option<Vec<NavEntry>>,
    columns: Option<Vec<RemoteColumn>>,
    /// The cubes and perspectives of each database read.
    cubes: HashMap<String, Vec<cube::CubeEntry>>,
    /// The contents of each (database, cube or perspective) read.
    metas: HashMap<(String, String), cube::Meta>,
}

/// Most databases, cubes, dimensions, levels or measures listed.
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
                     of {})",
                    self.dialect.product(),
                    self.key,
                    match self.dialect {
                        Dialect::AnalysisServices => "msmdpump.dll",
                        Dialect::AtScale => "the XMLA endpoint",
                    }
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

    /// The database a navigation path is in and the rest of the path (a database of
    /// `AnalysisServices.Databases` is the path's first name).
    fn split<'p>(&self, path: &'p [String]) -> Option<(String, &'p [String])> {
        match &self.database {
            Some(d) => Some((d.clone(), path)),
            None => path.split_first().map(|(d, rest)| (d.clone(), rest)),
        }
    }

    /// A schema rowset of the database `db`, restricted to `restrictions`.
    fn rowset(
        &mut self,
        db: &str,
        request_type: &str,
        restrictions: &[(&str, &str)],
    ) -> Result<RemoteRows, ConnectError> {
        if self.dialect == Dialect::AtScale {
            return self
                .select(request_type, Some(db))
                .and_then(|rows| restrict(rows, restrictions));
        }
        let mut props = vec![("Catalog", db)];
        props.extend(self.props());
        let body = soap::discover(request_type, restrictions, &props).map_err(unsupported)?;
        let c = self.credential()?;
        self.client.call(&c, "Discover", body, MAX_LISTING)
    }

    /// The AtScale dialect's read of a schema rowset: `SELECT <columns> FROM $system.<rowset>`
    /// as an `Execute`, in the catalog `db` (none for the catalogs themselves).
    fn select(&mut self, request_type: &str, db: Option<&str>) -> Result<RemoteRows, ConnectError> {
        let Some(columns) = atscale_columns(request_type) else {
            return Err(unsupported(format!(
                "{}: bicraft does not read the schema rowset {request_type}",
                self.dialect.product()
            )));
        };
        let statement = format!("SELECT {columns} FROM $system.{request_type}");
        let body = soap::select(&statement, db, &self.props()).map_err(unsupported)?;
        let c = self.credential()?;
        self.client.call(&c, "Execute", body, MAX_LISTING)
    }

    /// The cubes and perspectives of the database `db`.
    fn cubes(&mut self, db: &str) -> Result<Vec<cube::CubeEntry>, ConnectError> {
        if let Some(c) = self.cubes.get(db) {
            return Ok(c.clone());
        }
        let rows = self.rowset(db, "MDSCHEMA_CUBES", &[("CATALOG_NAME", db)])?;
        let c = cube::cubes(&rows)?;
        self.cubes.insert(db.to_string(), c.clone());
        Ok(c)
    }

    /// The database and the cube or perspective at `path` (`[cube, view]` under the database).
    fn view(&mut self, path: &[String]) -> Result<(String, String), ConnectError> {
        let Some((db, [cube_name, view])) = self.split(path) else {
            return Err(unsupported(format!(
                "{}: a database holds cubes, each holding the cube and its perspectives",
                answer::PRODUCT
            )));
        };
        let (cube_name, view) = (cube_name.clone(), view.clone());
        let listed = self.cubes(&db)?.iter().any(|c| {
            c.name == view && (c.name == cube_name || c.base.as_deref() == Some(cube_name.as_str()))
        });
        if !listed {
            return Err(ConnectError::new(
                ConnectErrorKind::DataSource,
                format!(
                    "{}: the database `{db}` has no cube or perspective `{view}` of the cube `{cube_name}`",
                    answer::PRODUCT
                ),
            ));
        }
        Ok((db, view))
    }

    /// The dimensions, levels and measures of the cube or perspective `view`.
    fn meta(&mut self, db: &str, view: &str) -> Result<cube::Meta, ConnectError> {
        let key = (db.to_string(), view.to_string());
        if let Some(m) = self.metas.get(&key) {
            return Ok(m.clone());
        }
        let r = [("CATALOG_NAME", db), ("CUBE_NAME", view)];
        let dimensions = self.rowset(db, "MDSCHEMA_DIMENSIONS", &r)?;
        let levels = self.rowset(db, "MDSCHEMA_LEVELS", &r)?;
        let measures = self.rowset(db, "MDSCHEMA_MEASURES", &r)?;
        let m = cube::meta(&dimensions, &levels, &measures, self.typed_measures)?;
        self.metas.insert(key, m.clone());
        Ok(m)
    }

    /// Runs the statement: its columns only (`schema_only`) or its rows too.
    fn run(&mut self, schema_only: bool, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let (Some(db), Some(q)) = (&self.database, &self.query) else {
            return Err(unsupported(A_CUBE));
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
        Ok(match (self.database.is_some(), path) {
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
        if self.query.is_some() {
            return Err(unsupported(STATEMENT));
        }
        if let Some((db, rest)) = self.split(path) {
            let entry = |name: &str, kind: &str, leaf: bool| NavEntry {
                name: name.to_string(),
                kind: kind.into(),
                leaf,
                fields: vec![("Id".into(), name.to_string())],
            };
            let cubes = self.cubes(&db)?;
            return match rest {
                // the cubes
                [] => Ok(cubes
                    .iter()
                    .filter(|c| c.base.is_none())
                    .map(|c| entry(&c.name, "Cube", false))
                    .collect()),
                // the cube and its perspectives
                [name] if cubes.iter().any(|c| c.name == *name && c.base.is_none()) => Ok(cubes
                    .iter()
                    .filter(|c| c.name == *name || c.base.as_deref() == Some(name.as_str()))
                    .map(|c| {
                        entry(
                            &c.name,
                            if c.base.is_none() { "Cube" } else { "Perspective" },
                            true,
                        )
                    })
                    .collect()),
                [name] => Err(ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("{}: the database `{db}` has no cube `{name}`", answer::PRODUCT),
                )),
                _ => Err(unsupported(A_CUBE)),
            };
        }
        if let Some(l) = &self.listing {
            return Ok(l.clone());
        }
        let rows = if self.dialect == Dialect::AtScale {
            self.select("DBSCHEMA_CATALOGS", None)?
        } else {
            let body = soap::discover("DBSCHEMA_CATALOGS", &[], &self.props()).map_err(unsupported)?;
            let c = self.credential()?;
            self.client.call(&c, "Discover", body, MAX_LISTING)?
        };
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

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        if self.split(path).is_some() { &["Id"] } else { &[] }
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        if self.query.is_none() {
            let (db, view) = self.view(path)?;
            return Ok(cube::columns(&self.meta(&db, &view)?));
        }
        if !path.is_empty() {
            return Err(unsupported(STATEMENT));
        }
        if let Some(c) = &self.columns {
            return Ok(c.clone());
        }
        let c = self.run(true, 0)?.columns;
        self.columns = Some(c.clone());
        Ok(c)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if !q.table.is_empty() || self.query.is_none() {
            return Err(unsupported(A_CUBE));
        }
        self.run(false, max_rows)
    }

    fn folds_cube(&self) -> bool {
        self.query.is_none()
    }

    fn fetch_cube(&mut self, q: &CubeQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let (db, view) = self.view(&q.table)?;
        if q.columns.is_empty() {
            return Ok(RemoteRows::default());
        }
        let meta = self.meta(&db, &view)?;
        let plan = cube::plan(&view, &meta, q)?;
        let body = soap::mdx(&plan.mdx, &db, &self.props()).map_err(unsupported)?;
        let c = self.credential()?;
        let set = self.client.call_with(&c, "Execute", body, |bytes| {
            answer::read_mddataset(bytes, max_rows)
        })?;
        cube::rows(&plan, &set, &q.filter, q.limit, max_rows)
    }

    fn cube_fields(&mut self, path: &[String]) -> Result<Option<CubeFields>, ConnectError> {
        if self.query.is_some() {
            return Ok(None);
        }
        let (db, view) = self.view(path)?;
        let meta = self.meta(&db, &view)?;
        cube::fields(&meta).map(Some)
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

/// An `AtScale.Cubes` source: the catalogs of the endpoint, each a database of cubes as
/// [`XmlaSource`] reads them, its messages naming AtScale.
struct AtScaleSource(XmlaSource);

/// `e` with its leading product name AtScale's.
fn relabel(mut e: ConnectError) -> ConnectError {
    if let Some(rest) = e.message.strip_prefix(answer::PRODUCT) {
        e.message = format!("{}{rest}", Dialect::AtScale.product());
    }
    e
}

impl Source for AtScaleSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        self.0.lookup(path, name, kind).map_err(relabel)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        self.0.list(path).map_err(relabel)
    }

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        self.0.fields(path)
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.0.columns(path).map_err(relabel)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        self.0.fetch(q, max_rows).map_err(relabel)
    }

    fn folds_cube(&self) -> bool {
        self.0.folds_cube()
    }

    fn fetch_cube(&mut self, q: &CubeQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        self.0.fetch_cube(q, max_rows).map_err(relabel)
    }

    fn cube_fields(&mut self, path: &[String]) -> Result<Option<CubeFields>, ConnectError> {
        self.0.cube_fields(path).map_err(relabel)
    }

    fn root_is_table(&self) -> bool {
        false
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
        // without Query: the database's cubes
        assert!(open(db, vec![t(url), t("Sales")]).is_ok());
        assert!(open(db, vec![t(url), t("Sales"), rec(vec![])]).is_ok());
        for (f, bad) in [
            (db, vec![]),
            (db, vec![t(url)]),
            (
                db,
                vec![t(url), t("Sales"), rec(vec![("TypedMeasureColumns", t("yes"))])],
            ),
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
