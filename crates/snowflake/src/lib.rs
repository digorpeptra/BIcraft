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
//! query: no other host, no proxy, no redirect. Authentication is a programmatic access token, or a
//! user's private key (`keypair.rs`), which the caller supplies through a [`TokenProvider`], read once, at
//! the first request; it is never logged, displayed or written. See `docs/formats/data-sources.md`, *Snowflake*.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod api;
mod keypair;
pub mod sql;
mod types;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use api::{Executed, read_answer};
use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, NativeQuery, NavEntry, RemoteColumn, RemoteQuery,
    RemoteRows, Source,
};
use bicraft_data::remote_sql::{self, TestEndpoint};
use bicraft_data::told::{Asks, Told};

/// The environment variable the engine reads the token from.
pub const TOKEN_ENV: &str = "BICRAFT_SNOWFLAKE_TOKEN";
/// The environment variable naming a file that holds the token (when [`TOKEN_ENV`] is unset).
pub const TOKEN_FILE_ENV: &str = "BICRAFT_SNOWFLAKE_TOKEN_FILE";
/// The environment variables of a sign-in by key pair (when there is no token): the user, and the file that
/// holds their private key.
pub const USER_ENV: &str = "BICRAFT_SNOWFLAKE_USER";
pub const KEY_FILE_ENV: &str = "BICRAFT_SNOWFLAKE_PRIVATE_KEY_FILE";
/// Largest token file read.
const MAX_TOKEN_FILE: u64 = 16 * 1024;

/// What a request is signed with: a programmatic access token, or the tokens made with a user's private key.
/// Its `Debug` output hides it; it has no `Display`.
#[derive(Clone)]
pub struct Token(Held);

#[derive(Clone)]
enum Held {
    Access(Arc<str>),
    Pair(keypair::KeyPair),
}

impl Token {
    /// A token from its text (surrounding blanks removed); `None` when empty.
    pub fn new(text: &str) -> Option<Self> {
        let t = text.trim();
        (!t.is_empty()).then(|| Self(Held::Access(t.into())))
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

    /// The sign-in of `user` with the private key in the PEM file at `path`. No error shows the key.
    pub fn from_key_file(user: &str, path: &Path) -> Result<Self, String> {
        keypair::KeyPair::from_file(user, path).map(|pair| Self(Held::Pair(pair)))
    }

    /// What a request to `host` says: its token, and the kind of token it is.
    pub(crate) fn says(&self, host: &str) -> Result<(String, &'static str), String> {
        match &self.0 {
            Held::Access(text) => Ok((text.to_string(), "PROGRAMMATIC_ACCESS_TOKEN")),
            Held::Pair(pair) => Ok((pair.token(host)?, "KEYPAIR_JWT")),
        }
    }

    /// Whose it is: another one may see other rows.
    fn whose(&self) -> String {
        match &self.0 {
            Held::Access(text) => text.to_string(),
            Held::Pair(pair) => pair.whose(),
        }
    }

    /// The text that no message may show.
    pub(crate) fn hidden(&self) -> Option<String> {
        match &self.0 {
            Held::Access(text) => Some(text.to_string()),
            Held::Pair(pair) => pair.last(),
        }
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(***)")
    }
}

/// The token of the environment: [`TOKEN_ENV`], else the file [`TOKEN_FILE_ENV`] names, else the key pair of
/// [`USER_ENV`] and [`KEY_FILE_ENV`]; else why there is none.
pub fn token_from_env() -> Result<Token, String> {
    if let Some(t) = bicraft_env::var(TOKEN_ENV).ok().as_deref().and_then(Token::new) {
        return Ok(t);
    }
    let file = |name: &str| bicraft_env::var_os(name).filter(|p| !p.is_empty());
    if let Some(p) = file(TOKEN_FILE_ENV) {
        return Token::from_file(Path::new(&p)).map_err(|e| format!("{e} ({TOKEN_FILE_ENV})"));
    }
    if let Some(p) = file(KEY_FILE_ENV) {
        let user = bicraft_env::var(USER_ENV).unwrap_or_default();
        return Token::from_key_file(&user, Path::new(&p))
            .map_err(|e| format!("{e} ({USER_ENV}, {KEY_FILE_ENV})"));
    }
    Err(format!(
        "no Snowflake token: set the environment variable {TOKEN_ENV} (a programmatic access \
         token), or {TOKEN_FILE_ENV} to a file that holds it, or {USER_ENV} and {KEY_FILE_ENV} to a user and \
         the file of their private key, in the shell that runs bicraft; it is read at refresh time and never stored"
    ))
}

/// Where the token comes from, asked once, at the first request: the environment, a masked
/// console prompt, … (`Err`: why there is none, shown to the user).
pub type TokenProvider = Arc<dyn Fn() -> Result<Token, String> + Send + Sync>;

/// Tokens kept for one account host (the session's `source.credentials`), asked at each request
/// before the [`TokenProvider`]: `None` for a host without one.
pub type HostTokens = bicraft_data::remote_sql::HostTokens<Token>;

/// The token, fetched once from its provider and shared by every client of a connector.
pub(crate) type TokenCell = bicraft_data::remote_sql::TokenCell<Token>;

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

/// Column lists by (host, table path), shared by the tables of one refresh.
type ColumnCache = Arc<Mutex<HashMap<(String, Vec<String>), Described>>>;

/// The columns of a table, and the number of decimals of those that are decimal numbers.
type Described = (Vec<RemoteColumn>, Vec<(String, i64)>);

/// Clients by (host, warehouse, role).
type Clients = Mutex<HashMap<(String, String, Option<String>), Arc<api::Client>>>;

/// The Snowflake connector ([`Connector`] named `snowflake`).
pub struct SnowflakeConnector {
    token: TokenCell,
    settings: Settings,
    endpoint: Option<TestEndpoint>,
    log: Arc<Mutex<Vec<Executed>>>,
    clients: Clients,
    columns: ColumnCache,
    told: Option<Told>,
}

impl SnowflakeConnector {
    pub fn new(token: TokenProvider, settings: Settings) -> Self {
        Self {
            token: TokenCell::new(token),
            settings,
            endpoint: None,
            log: Arc::new(Mutex::new(Vec::new())),
            clients: Mutex::new(HashMap::new()),
            columns: Arc::new(Mutex::new(HashMap::new())),
            told: None,
        }
    }

    /// The connector asking for the tables and their columns only when `told` does not say.
    #[must_use]
    pub fn with_told(mut self, told: Option<Told>) -> Self {
        self.told = told;
        self
    }

    /// Asks `tokens` for an account host's token at each request, before the provider.
    pub fn with_host_tokens(mut self, tokens: HostTokens) -> Self {
        self.token.set_hosts(tokens);
        self
    }

    /// Sends the requests for account host `host` to `base` instead (`http://127.0.0.1:<port>`
    /// or `http://localhost:<port>`): for tests against a local fake server only.
    pub fn with_test_endpoint(mut self, host: &str, base: &str) -> Result<Self, String> {
        self.endpoint = Some(TestEndpoint::new(host, base)?);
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
        let (base, loopback) = remote_sql::base_url(self.endpoint.as_ref(), host);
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
            native: None,
            told: self.told.as_ref().map(|t| t.of_call(function, args)),
        }))
    }
}

/// The navigation tree and queries of one connector call.
struct SfSource {
    client: Arc<api::Client>,
    columns: ColumnCache,
    listings: HashMap<Vec<String>, Vec<NavEntry>>,
    /// `Value.NativeQuery`: the root is this statement's answer, and nothing folds into it.
    native: Option<sql::Statement>,
    /// What the server said to the other sources of the question ([`SfSource::shared`]).
    told: Option<Asks>,
}

impl SfSource {
    /// The columns of the table at `path`, asked for once.
    fn described(&mut self, path: &[String]) -> Result<Described, ConnectError> {
        let key = (self.client.host.clone(), path.to_vec());
        if let Some(c) = self.columns.lock().ok().and_then(|m| m.get(&key).cloned()) {
            return Ok(c);
        }
        let told = self.shared(&format!("columns of {path:?}"), |s| {
            let a = s.client.run(&sql::columns(path), 0)?;
            Ok((a.columns, a.scales))
        })?;
        if let Ok(mut m) = self.columns.lock() {
            m.insert(key, told.clone());
        }
        Ok(told)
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

impl SfSource {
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
        let Ok(c) = self.client.token() else {
            return ask(self);
        };
        told.ask(&c.whose(), what, || ask(self))
    }

    /// The statement of `q`, with the columns its row expressions read
    /// ([`RemoteQuery::typed`]).
    fn statement(&mut self, q: &RemoteQuery) -> Result<sql::Statement, ConnectError> {
        let columns = q.typed(self)?;
        sql::select(q, &columns).map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))
    }

    /// The names that a `SHOW` command gives, asked for a page at a time: `page` is its statement after a name.
    fn shown(&self, page: impl Fn(Option<&str>) -> sql::Statement) -> Result<Vec<String>, ConnectError> {
        let mut names: Vec<String> = Vec::new();
        let mut known: HashSet<String> = HashSet::new();
        loop {
            let a = self
                .client
                .run(&page(names.last().map(String::as_str)), MAX_LISTING)?;
            let before = names.len();
            names.extend(texts(&a, "name").into_iter().filter(|n| known.insert(n.clone())));
            if a.rows.len() < sql::SHOW_ROWS {
                return Ok(names);
            }
            if names.len() == before || names.len() >= MAX_LISTING {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!(
                        "Snowflake lists more than {before} names here, and BIcraft cannot read the next ones"
                    ),
                ));
            }
        }
    }

    /// What is at `path`, asked of the server.
    fn ask_list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(match path {
            [] => self
                .shown(sql::databases)?
                .into_iter()
                .map(|n| entry(n, "Database", false))
                .collect(),
            [d] => self
                .shown(|last| sql::schemas(d, last))?
                .into_iter()
                .map(|n| entry(n, "Schema", false))
                .collect(),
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
        })
    }
}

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
        let out = self.shared(&format!("in {path:?}"), |s| s.ask_list(path))?;
        self.listings.insert(path.to_vec(), out.clone());
        Ok(out)
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.described(path).map(|(columns, _)| columns)
    }

    fn whole_decimals(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let (_, scales) = self.described(path)?;
        Ok(scales
            .into_iter()
            .filter(|(_, n)| *n == 0)
            .map(|(c, _)| c)
            .collect())
    }

    fn cents(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let (_, scales) = self.described(path)?;
        let cents = scales.into_iter().filter(|(_, n)| (0..=4).contains(n));
        Ok(cents.map(|(c, _)| c).collect())
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if let (Some(st), []) = (&self.native, q.table.as_slice()) {
            return api::typed_rows(self.client.run(st, max_rows)?);
        }
        if q.table.len() != 3 {
            return Err(unsupported("a Snowflake table is database.schema.table"));
        }
        let st = self.statement(q)?;
        api::typed_rows(self.client.run(&st, max_rows)?)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        if let (Some(st), []) = (&self.native, q.table.as_slice()) {
            return Ok(Some(sql::native_text(st)));
        }
        if q.table.len() != 3 {
            return Ok(None);
        }
        Ok(Some(sql::native_text(&self.statement(q)?)))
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

    /// Text without a collation, or under `COLLATE(c, 'utf8')`, orders by its UTF-8 bytes.
    fn folds_text_order(&self) -> bool {
        true
    }

    fn folds_join(&self) -> bool {
        true
    }

    fn folds_upper_key(&self) -> bool {
        true
    }

    fn folds_union(&self) -> bool {
        true
    }

    fn root_is_table(&self) -> bool {
        self.native.is_some()
    }

    /// A database's or a schema's node runs the query there; `EnableFolding` is accepted, and
    /// the later steps run in the evaluator over the answer.
    fn native_query(
        &mut self,
        path: &[String],
        native: &NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        if self.native.is_some() || native.query.trim().is_empty() {
            return Err(unsupported(
                "Value.NativeQuery: the query is empty or its target is a native query",
            ));
        }
        let st = sql::Statement::native(&native.query, path, &native.parameters).map_err(unsupported)?;
        Ok(Some(Box::new(SfSource {
            client: Arc::clone(&self.client),
            columns: Arc::clone(&self.columns),
            listings: HashMap::new(),
            native: Some(st),
            told: None,
        })))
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
