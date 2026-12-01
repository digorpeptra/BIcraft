//! L3: the Snowflake connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`bicraft-cli refresh --allow-connector snowflake`, `model.refresh
//! {allow_connectors: ["snowflake"]}`), it runs the M function Power BI Desktop writes for
//! Snowflake, `Snowflake.Databases(server, warehouse [, options])`, through Snowflake's public
//! **SQL API v2**:
//!
//! - navigation: databases (`Kind = "Database"`), schemas (`"Schema"`), tables and views
//!   (`"Table"`, `"View"`); a key lookup by name and kind needs no query;
//! - the folded query of a table ([`bicraft_data::connect::RemoteQuery`]) as one `SELECT` with
//!   bind variables ([`sql`]);
//! - Snowflake types mapped to M types (`types.rs`).
//!
//! Network access is limited to `https://<account>.snowflakecomputing.com` (or `.cn`) of the
//! query: no other host, no proxy, no redirect. Authentication is a programmatic access token
//! the caller supplies through a [`TokenProvider`], read once, at the first request; it is never
//! logged, displayed or written. See `docs/formats/data-sources.md`, *Snowflake*.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod api;
pub mod sql;
mod types;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use api::Executed;
use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, NavEntry, RemoteColumn, RemoteQuery, RemoteRows, Source,
};

/// The environment variable the engine reads the token from.
pub const TOKEN_ENV: &str = "BICRAFT_SNOWFLAKE_TOKEN";
/// The environment variable naming a file that holds the token (when [`TOKEN_ENV`] is unset).
pub const TOKEN_FILE_ENV: &str = "BICRAFT_SNOWFLAKE_TOKEN_FILE";
/// Largest token file read.
const MAX_TOKEN_FILE: u64 = 16 * 1024;

/// A programmatic access token. Its `Debug` output hides it; it has no `Display`.
#[derive(Clone)]
pub struct Token(Arc<str>);

impl Token {
    /// A token from its text (surrounding blanks removed); `None` when empty.
    pub fn new(text: &str) -> Option<Self> {
        let t = text.trim();
        (!t.is_empty()).then(|| Self(t.into()))
    }

    /// The token in the file at `path` (blanks and a final newline removed). The error names
    /// neither the path's content nor the token.
    pub fn from_file(path: &Path) -> Result<Self, String> {
        use std::io::Read as _;
        let mut text = String::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(MAX_TOKEN_FILE).read_to_string(&mut text))
            .map_err(|e| format!("the Snowflake token file cannot be read ({})", e.kind()))?;
        Self::new(&text).ok_or_else(|| "the Snowflake token file is empty".to_string())
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(***)")
    }
}

/// The token of the environment: [`TOKEN_ENV`], else the file [`TOKEN_FILE_ENV`] names; else why
/// there is none.
pub fn token_from_env() -> Result<Token, String> {
    if let Some(t) = bicraft_env::var(TOKEN_ENV).ok().as_deref().and_then(Token::new) {
        return Ok(t);
    }
    match bicraft_env::var_os(TOKEN_FILE_ENV).filter(|p| !p.is_empty()) {
        Some(p) => Token::from_file(Path::new(&p)).map_err(|e| format!("{e} ({TOKEN_FILE_ENV})")),
        None => Err(format!(
            "no Snowflake token: set the environment variable {TOKEN_ENV} (a programmatic access \
             token), or {TOKEN_FILE_ENV} to a file that holds it, in the shell that runs bicraft; it \
             is read at refresh time and never stored"
        )),
    }
}

/// Where the token comes from, asked once, at the first request: the environment, a masked
/// console prompt, … (`Err`: why there is none, shown to the user).
pub type TokenProvider = Arc<dyn Fn() -> Result<Token, String> + Send + Sync>;

/// The token, fetched once from its provider and shared by every client of a connector.
#[derive(Clone)]
pub(crate) struct TokenCell {
    provider: TokenProvider,
    value: Arc<Mutex<Option<Result<Token, String>>>>,
}

impl TokenCell {
    fn get(&self) -> Result<Token, ConnectError> {
        let mut slot = self
            .value
            .lock()
            .map_err(|_| ConnectError::new(ConnectErrorKind::Credentials, "the token store is unusable"))?;
        if slot.is_none() {
            *slot = Some((self.provider)());
        }
        match slot.as_ref() {
            Some(Ok(t)) => Ok(t.clone()),
            Some(Err(why)) => Err(ConnectError::new(ConnectErrorKind::Credentials, why.clone())),
            None => Err(ConnectError::new(ConnectErrorKind::Credentials, "no token")),
        }
    }

    /// The token if it was already read (for redaction).
    fn peek(&self) -> Option<Token> {
        self.value.lock().ok()?.as_ref()?.as_ref().ok().cloned()
    }
}

/// How the connector talks to the API.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Longest time one statement may take: sent as the statement's `timeout`, and the client
    /// cancels it past that.
    pub max_wait: Duration,
    /// First and longest interval between two status polls.
    pub poll_initial: Duration,
    pub poll_max: Duration,
    /// Retries of a request answered HTTP 429/5xx or failing in transport, and the first delay.
    pub retries: u32,
    pub retry_delay: Duration,
    /// Timeout of one HTTP request and the largest response read (after decompression).
    pub request_timeout: Duration,
    pub max_response_bytes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_wait: Duration::from_secs(15 * 60),
            poll_initial: Duration::from_millis(500),
            poll_max: Duration::from_secs(5),
            retries: 4,
            retry_delay: Duration::from_millis(500),
            request_timeout: Duration::from_secs(120),
            max_response_bytes: 512 << 20,
        }
    }
}

/// A test endpoint: requests for account host `host` go to `base` (plain HTTP on a loopback
/// address only).
#[derive(Debug, Clone)]
struct Endpoint {
    host: String,
    base: String,
}

/// Column lists by (host, table path), shared by the tables of one refresh.
type ColumnCache = Arc<Mutex<HashMap<(String, Vec<String>), Vec<RemoteColumn>>>>;

/// Clients by (host, warehouse, role).
type Clients = Mutex<HashMap<(String, String, Option<String>), Arc<api::Client>>>;

/// The Snowflake connector ([`Connector`] named `snowflake`).
pub struct SnowflakeConnector {
    token: TokenCell,
    settings: Settings,
    endpoint: Option<Endpoint>,
    log: Arc<Mutex<Vec<Executed>>>,
    clients: Clients,
    columns: ColumnCache,
}

impl SnowflakeConnector {
    pub fn new(token: TokenProvider, settings: Settings) -> Self {
        Self {
            token: TokenCell {
                provider: token,
                value: Arc::new(Mutex::new(None)),
            },
            settings,
            endpoint: None,
            log: Arc::new(Mutex::new(Vec::new())),
            clients: Mutex::new(HashMap::new()),
            columns: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Sends the requests for account host `host` to `base` instead (`http://127.0.0.1:<port>`
    /// or `http://localhost:<port>`): for tests against a local fake server only.
    pub fn with_test_endpoint(mut self, host: &str, base: &str) -> Result<Self, String> {
        let b = base.trim_end_matches('/').to_ascii_lowercase();
        let rest = b
            .strip_prefix("http://127.0.0.1:")
            .or_else(|| b.strip_prefix("http://localhost:"))
            .ok_or("a test endpoint must be http://127.0.0.1:<port> or http://localhost:<port>")?;
        if rest.is_empty() || !rest.bytes().all(|c| c.is_ascii_digit()) {
            return Err("a test endpoint must be http://127.0.0.1:<port> or http://localhost:<port>".into());
        }
        self.endpoint = Some(Endpoint {
            host: host.to_ascii_lowercase(),
            base: b,
        });
        Ok(self)
    }

    /// The statements run so far (and clears the list).
    pub fn take_log(&self) -> Vec<Executed> {
        self.log
            .lock()
            .map(|mut l| std::mem::take(&mut *l))
            .unwrap_or_default()
    }

    fn client(&self, host: &str, warehouse: &str, role: Option<String>) -> Arc<api::Client> {
        let key = (host.to_string(), warehouse.to_string(), role.clone());
        let mut clients = match self.clients.lock() {
            Ok(c) => c,
            Err(p) => p.into_inner(),
        };
        if let Some(c) = clients.get(&key) {
            return Arc::clone(c);
        }
        let (base, loopback) = match &self.endpoint {
            Some(e) if e.host == host => (e.base.clone(), true),
            _ => (format!("https://{host}"), false),
        };
        let c = Arc::new(api::Client::new(
            host.to_string(),
            base,
            (warehouse.to_string(), role),
            loopback,
            self.token.clone(),
            self.settings.clone(),
            Arc::clone(&self.log),
        ));
        clients.insert(key, Arc::clone(&c));
        c
    }
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// The account host of the first argument: `<account>.snowflakecomputing.com` (or `.cn`), with
/// or without `https://`, a trailing `/` and the port 443.
pub fn parse_host(text: &str) -> Result<String, String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let t = lower
        .strip_prefix("https://")
        .unwrap_or(&lower)
        .trim_end_matches('/');
    let name = t.strip_suffix(":443").unwrap_or(t);
    let label_ok = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && l.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    let domain_ok = [".snowflakecomputing.com", ".snowflakecomputing.cn"]
        .iter()
        .any(|d| name.strip_suffix(d).is_some_and(|a| !a.is_empty()));
    if !domain_ok || name.len() > 253 || !name.split('.').all(label_ok) {
        return Err(format!(
            "`{text}` is not a Snowflake account host (expected a name such as \
             myorg-myaccount.snowflakecomputing.com, without a path)"
        ));
    }
    Ok(name.to_string())
}

/// A warehouse or role name as the API takes it (an identifier, at most 255 characters).
fn parse_name(text: &str, what: &str) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() || t.chars().count() > 255 || t.chars().any(char::is_control) {
        return Err(format!("`{text}` is not a Snowflake {what} name"));
    }
    Ok(t.to_string())
}

impl Connector for SnowflakeConnector {
    fn name(&self) -> &'static str {
        "snowflake"
    }

    fn handles(&self, function: &str) -> bool {
        function == "Snowflake.Databases"
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let text = |i: usize, what: &str| match args.get(i) {
            Some(Arg::Text(t)) => Ok(t.clone()),
            _ => Err(unsupported(format!("{function}: the {what} must be text"))),
        };
        let host = parse_host(&text(0, "server")?).map_err(unsupported)?;
        let warehouse = parse_name(&text(1, "warehouse")?, "warehouse").map_err(unsupported)?;
        let role = match args.get(2) {
            None | Some(Arg::Null) => None,
            Some(Arg::Record(fields)) => match fields.iter().find(|(k, _)| k == "Role") {
                None | Some((_, Arg::Null)) => None,
                Some((_, Arg::Text(r))) => Some(parse_name(r, "role").map_err(unsupported)?),
                Some(_) => return Err(unsupported(format!("{function}: the Role option must be text"))),
            },
            Some(_) => return Err(unsupported(format!("{function}: the options must be a record"))),
        };
        if args.len() > 3 {
            return Err(unsupported(format!("{function} takes at most 3 arguments")));
        }
        Ok(Box::new(SfSource {
            client: self.client(&host, &warehouse, role),
            columns: Arc::clone(&self.columns),
            listings: HashMap::new(),
        }))
    }
}

/// The navigation tree and queries of one connector call.
struct SfSource {
    client: Arc<api::Client>,
    columns: ColumnCache,
    listings: HashMap<Vec<String>, Vec<NavEntry>>,
}

fn entry(name: String, kind: &str, leaf: bool) -> NavEntry {
    NavEntry {
        name,
        kind: kind.to_string(),
        leaf,
        fields: Vec::new(),
    }
}

/// Text in the column named `column` of every row (the `name` column of `SHOW …`).
fn texts(a: &api::Answer, column: &str) -> Vec<String> {
    let Some(i) = a.columns.iter().position(|c| c.name.eq_ignore_ascii_case(column)) else {
        return Vec::new();
    };
    a.rows
        .iter()
        .filter_map(|r| r.get(i).and_then(|v| v.as_str()).map(str::to_string))
        .collect()
}

const MAX_LISTING: usize = 1_000_000;

impl Source for SfSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(match (path.len(), kind) {
            (0, Some("Database")) => Some(entry(name.to_string(), "Database", false)),
            (1, Some("Schema")) => Some(entry(name.to_string(), "Schema", false)),
            (2, Some(k @ ("Table" | "View"))) => Some(entry(name.to_string(), k, true)),
            _ => None,
        })
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if let Some(l) = self.listings.get(path) {
            return Ok(l.clone());
        }
        let out: Vec<NavEntry> = match path {
            [] => {
                let a = self.client.run(&sql::databases(), MAX_LISTING)?;
                texts(&a, "name")
                    .into_iter()
                    .map(|n| entry(n, "Database", false))
                    .collect()
            }
            [d] => {
                let a = self.client.run(&sql::schemas(d), MAX_LISTING)?;
                texts(&a, "name")
                    .into_iter()
                    .map(|n| entry(n, "Schema", false))
                    .collect()
            }
            [d, s] => {
                let a = self.client.run(&sql::tables(d, s), MAX_LISTING)?;
                a.rows
                    .iter()
                    .filter_map(|r| {
                        let name = r.first()?.as_str()?.to_string();
                        let ty = r
                            .get(1)
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_ascii_uppercase();
                        Some(entry(
                            name,
                            if ty.contains("VIEW") { "View" } else { "Table" },
                            true,
                        ))
                    })
                    .collect()
            }
            _ => {
                return Err(unsupported(
                    "Snowflake navigation goes three levels deep (database, schema, table)",
                ));
            }
        };
        self.listings.insert(path.to_vec(), out.clone());
        Ok(out)
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let key = (self.client.host.clone(), path.to_vec());
        if let Some(c) = self.columns.lock().ok().and_then(|m| m.get(&key).cloned()) {
            return Ok(c);
        }
        let a = self.client.run(&sql::columns(path), 0)?;
        if let Ok(mut m) = self.columns.lock() {
            m.insert(key, a.columns.clone());
        }
        Ok(a.columns)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if q.table.len() != 3 {
            return Err(unsupported("a Snowflake table is database.schema.table"));
        }
        let a = self.client.run(&sql::select(q), max_rows)?;
        let width = a.columns.len();
        let mut rows = Vec::with_capacity(a.rows.len());
        for (ri, r) in a.rows.into_iter().enumerate() {
            if r.len() != width {
                return Err(ConnectError::new(
                    ConnectErrorKind::Network,
                    format!(
                        "Snowflake: row {} has {} values for {width} columns",
                        ri + 1,
                        r.len()
                    ),
                ));
            }
            let mut out = Vec::with_capacity(width);
            for (v, c) in r.iter().zip(&a.columns) {
                out.push(types::value(v, c.ty).map_err(|e| {
                    ConnectError::new(
                        ConnectErrorKind::DataSource,
                        format!("Snowflake: column `{}`, row {}: {e}", c.name, ri + 1),
                    )
                })?);
            }
            rows.push(out);
        }
        Ok(RemoteRows {
            columns: a.columns,
            rows,
        })
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        if q.table.len() != 3 {
            return Ok(None);
        }
        Ok(Some(sql::native_text(&sql::select(q))))
    }

    fn folds_group(&self) -> bool {
        true
    }

    fn folds_join(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_and_names() {
        assert_eq!(
            parse_host("xy12345.eu-west-1.snowflakecomputing.com").unwrap(),
            "xy12345.eu-west-1.snowflakecomputing.com"
        );
        assert_eq!(
            parse_host(" https://MyOrg-My_Acct.snowflakecomputing.com:443/ ").unwrap(),
            "myorg-my_acct.snowflakecomputing.com"
        );
        for bad in [
            "",
            "snowflakecomputing.com",
            ".snowflakecomputing.com",
            "evil.example",
            "acct.snowflakecomputing.com.evil.example",
            "acct.snowflakecomputing.com/path",
            "acct.snowflakecomputing.com:8443",
            "user@acct.snowflakecomputing.com",
            "http://acct.snowflakecomputing.com",
            "a..b.snowflakecomputing.com",
            "a b.snowflakecomputing.com",
        ] {
            assert!(parse_host(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_name(" COMPUTE_WH ", "warehouse").unwrap(), "COMPUTE_WH");
        assert!(parse_name("", "warehouse").is_err());
        assert!(parse_name("a\nb", "role").is_err());
    }

    #[test]
    fn token_is_hidden() {
        let t = Token::new(" pat-secret ").unwrap();
        assert_eq!(format!("{t:?}"), "Token(***)");
        assert!(Token::new("  ").is_none());
    }
}
