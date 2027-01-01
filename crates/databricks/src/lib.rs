//! L3: the Databricks connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`bicraft-cli refresh --allow-connector databricks`, `model.refresh
//! {allow_connectors: ["databricks"]}`), it runs the M functions Power BI Desktop writes for
//! Databricks, `DatabricksMultiCloud.Catalogs(host, httpPath, options)` and
//! `Databricks.Catalogs(…)`, through the **SQL Statement Execution API** of a SQL warehouse
//! (the warehouse id is the last segment of the HTTP path `/sql/1.0/warehouses/<id>`):
//!
//! - navigation: catalogs (`Kind = "Database"`), schemas (`"Schema"`), tables and views
//!   (`"Table"`, `"View"`); a key lookup by name and kind needs no query;
//! - the folded query of a table ([`bicraft_data::connect::RemoteQuery`]) as one `SELECT`
//!   with named parameters ([`sql`]);
//! - Databricks types mapped to M types ([`types`]).
//!
//! Network access is limited to `https://<host>` of the query (no redirect); large results come as
//! Arrow files through presigned `EXTERNAL_LINKS` only when [`Settings::external_links`] allows it
//! (`docs/formats/databricks-results.md`).
//! Authentication is a personal access token (or any bearer token) the caller supplies through a
//! [`TokenProvider`], read once, at the first request; it is never logged, displayed or written.
//! See `docs/formats/data-sources.md`, *Databricks*.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod api;
mod arrow;
mod links;
pub mod sql;
mod types;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use api::{Executed, read_answer};
use bicraft_data::connect::{
    Arg, ColumnChunks, ConnectError, ConnectErrorKind, Connector, NativeQuery, NavEntry, RemoteColumn,
    RemoteQuery, RemoteRows, Source,
};
use bicraft_data::remote_sql::{self, TestEndpoint};
use bicraft_data::told::{Asks, Told};

/// The environment variable the CLI and the MCP server read the token from.
pub const TOKEN_ENV: &str = "BICRAFT_DATABRICKS_TOKEN";

/// A bearer token. Its `Debug` output hides it; it has no `Display`.
#[derive(Clone)]
pub struct Token(Arc<str>);

impl Token {
    /// A token from its text (surrounding blanks removed); `None` when empty.
    pub fn new(text: &str) -> Option<Self> {
        let t = text.trim();
        (!t.is_empty()).then(|| Self(t.into()))
    }

    /// The token in environment variable `var`, when set and not empty.
    pub fn from_env(var: &str) -> Option<Self> {
        bicraft_env::var(var).ok().as_deref().and_then(Self::new)
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(***)")
    }
}

/// Where the token comes from, asked once, at the first request: an environment variable, a
/// masked console prompt, … (`Err`: why there is none, shown to the user).
pub type TokenProvider = Arc<dyn Fn() -> Result<Token, String> + Send + Sync>;

/// Tokens kept for one workspace host (the session's `source.credentials`), asked at each
/// request before the [`TokenProvider`]: `None` for a host without one.
pub type HostTokens = bicraft_data::remote_sql::HostTokens<Token>;

/// Whether the results of a workspace host may come as files of its cloud storage
/// ([`Settings::external_links`]), where that was chosen for it: `None` for a host without a choice.
pub type HostLinks = Arc<dyn Fn(&str) -> Option<bool> + Send + Sync>;

/// The token, fetched once from its provider and shared by every client of a connector.
pub(crate) type TokenCell = bicraft_data::remote_sql::TokenCell<Token>;

/// How the connector talks to the API.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Fetch large results as Arrow files through presigned cloud-storage links
    /// (`EXTERNAL_LINKS`): requests then also go to the cloud storage host the API names (without
    /// the token). Off: results are inline JSON, which the API caps at 25 MiB per statement.
    pub external_links: bool,
    /// Result files read at the same time.
    pub parallel_files: usize,
    /// Longest time the files of one result may take (the API keeps them one hour).
    pub files_wait: Duration,
    /// `wait_timeout` of a statement, in seconds (the API accepts 5–50).
    pub wait_timeout_s: u32,
    /// Longest time one statement may take before it is cancelled.
    pub max_wait: Duration,
    /// First and longest interval between two status polls.
    pub poll_initial: Duration,
    pub poll_max: Duration,
    /// Retries of a request answered HTTP 429/5xx or failing in transport, and the first delay.
    pub retries: u32,
    pub retry_delay: Duration,
    /// Timeout of one HTTP request and the largest response read.
    pub request_timeout: Duration,
    pub max_response_bytes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            external_links: false,
            parallel_files: 4,
            files_wait: Duration::from_secs(60 * 60),
            wait_timeout_s: 30,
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
type ColumnCache = Arc<Mutex<HashMap<(String, Vec<String>), Vec<RemoteColumn>>>>;

/// The Databricks connector ([`Connector`] named `databricks`).
pub struct DatabricksConnector {
    token: TokenCell,
    settings: Settings,
    links: Option<HostLinks>,
    endpoint: Option<TestEndpoint>,
    log: Arc<Mutex<Vec<Executed>>>,
    clients: Mutex<HashMap<(String, String), Arc<api::Client>>>,
    columns: ColumnCache,
    told: Option<Told>,
}

impl DatabricksConnector {
    pub fn new(token: TokenProvider, settings: Settings) -> Self {
        Self {
            token: TokenCell::new(token),
            settings,
            links: None,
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

    /// Asks `tokens` for a workspace host's token at each request, before the provider.
    pub fn with_host_tokens(mut self, tokens: HostTokens) -> Self {
        self.token.set_hosts(tokens);
        self
    }

    /// Asks `links` for each workspace host's choice, before [`Settings::external_links`].
    pub fn with_host_links(mut self, links: HostLinks) -> Self {
        self.links = Some(links);
        self
    }

    /// Sends the requests for workspace `host` to `base` instead (`http://127.0.0.1:<port>` or
    /// `http://localhost:<port>`): for tests against a local fake server only.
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

    fn client(&self, host: &str, warehouse: &str) -> Arc<api::Client> {
        let key = (host.to_string(), warehouse.to_string());
        let mut clients = match self.clients.lock() {
            Ok(c) => c,
            Err(p) => p.into_inner(),
        };
        if let Some(c) = clients.get(&key) {
            return Arc::clone(c);
        }
        let (base, loopback) = remote_sql::base_url(self.endpoint.as_ref(), host);
        let mut settings = self.settings.clone();
        if let Some(chosen) = self.links.as_ref().and_then(|f| f(host)) {
            settings.external_links = chosen;
        }
        let c = Arc::new(api::Client::new(
            host.to_string(),
            base,
            warehouse.to_string(),
            loopback,
            self.token.clone(),
            settings,
            Arc::clone(&self.log),
        ));
        clients.insert(key, Arc::clone(&c));
        c
    }
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// The workspace host of the first argument: a DNS name (with an optional port), with or
/// without `https://` and a trailing `/`.
pub fn parse_host(text: &str) -> Result<String, String> {
    let t = text.trim();
    let t = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("HTTPS://"))
        .unwrap_or(t)
        .trim_end_matches('/');
    let (name, port) = match t.rsplit_once(':') {
        Some((n, p)) => (n, Some(p)),
        None => (t, None),
    };
    let label_ok = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    let name_ok = !name.is_empty() && name.len() <= 253 && name.split('.').all(label_ok);
    let port_ok = port.is_none_or(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()));
    if !name_ok || !port_ok {
        return Err(format!(
            "`{text}` is not a Databricks workspace host (expected a name such as \
             dbc-1234abcd-5678.cloud.databricks.com, without a path)"
        ));
    }
    Ok(t.to_ascii_lowercase())
}

/// The SQL warehouse id of an HTTP path (`/sql/1.0/warehouses/<id>`, or the older
/// `/sql/1.0/endpoints/<id>`).
pub fn parse_warehouse(http_path: &str) -> Result<String, String> {
    let p = http_path.trim().trim_end_matches('/');
    let id = p
        .strip_prefix("/sql/1.0/warehouses/")
        .or_else(|| p.strip_prefix("/sql/1.0/endpoints/"))
        .or_else(|| p.strip_prefix("sql/1.0/warehouses/"))
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()));
    match id {
        Some(id) => Ok(id.to_string()),
        None if p.contains("protocolv1") => Err(format!(
            "`{http_path}` is a cluster HTTP path; bicraft reaches Databricks through the SQL \
             Statement Execution API, which runs on a SQL warehouse (/sql/1.0/warehouses/<id>)"
        )),
        None => Err(format!(
            "`{http_path}` is not a SQL warehouse HTTP path (/sql/1.0/warehouses/<id>)"
        )),
    }
}

impl Connector for DatabricksConnector {
    fn name(&self) -> &'static str {
        "databricks"
    }

    fn handles(&self, function: &str) -> bool {
        matches!(function, "DatabricksMultiCloud.Catalogs" | "Databricks.Catalogs")
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let text = |i: usize, what: &str| match args.get(i) {
            Some(Arg::Text(t)) => Ok(t.clone()),
            _ => Err(unsupported(format!("{function}: the {what} must be text"))),
        };
        let host = parse_host(&text(0, "host")?).map_err(unsupported)?;
        let warehouse = parse_warehouse(&text(1, "HTTP path")?).map_err(unsupported)?;
        match args.get(2) {
            None | Some(Arg::Null | Arg::Record(_)) => {}
            Some(_) => return Err(unsupported(format!("{function}: the options must be a record"))),
        }
        if args.len() > 3 {
            return Err(unsupported(format!("{function} takes at most 3 arguments")));
        }
        Ok(Box::new(DbxSource {
            client: self.client(&host, &warehouse),
            columns: Arc::clone(&self.columns),
            listings: HashMap::new(),
            native: None,
            told: self.told.as_ref().map(|t| t.of_call(function, args)),
        }))
    }
}

/// The navigation tree and queries of one connector call.
struct DbxSource {
    client: Arc<api::Client>,
    columns: ColumnCache,
    listings: HashMap<Vec<String>, Vec<NavEntry>>,
    /// `Value.NativeQuery`: the root is this statement's answer, and nothing folds into it.
    native: Option<sql::Statement>,
    /// What the server said to the other sources of the question ([`DbxSource::shared`]).
    told: Option<Asks>,
}

fn entry(name: String, kind: &str, leaf: bool) -> NavEntry {
    NavEntry {
        name,
        kind: kind.to_string(),
        leaf,
        fields: Vec::new(),
    }
}

/// Text in column `i` of every row (navigation listings).
fn texts(a: &api::Answer, i: usize) -> Vec<String> {
    a.rows
        .iter()
        .filter_map(|r| r.get(i).and_then(|v| v.as_str()).map(str::to_string))
        .collect()
}

const MAX_LISTING: usize = 1_000_000;

/// The most rows a query is limited to for its answer to be asked inline first.
const FEW_ROWS: u64 = 1_000;

impl DbxSource {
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
        told.ask(&&*c.0, what, || ask(self))
    }

    /// Runs `q` and writes its rows to `out`.
    fn rows(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        out: &mut api::Rows<'_, '_>,
    ) -> Result<(), ConnectError> {
        if let (Some(st), []) = (&self.native, q.table.as_slice()) {
            return self.client.fetch(st, false, max_rows, out);
        }
        if q.table.len() != 3 {
            return Err(unsupported("a Databricks table is catalog.schema.table"));
        }
        // a limit, or a grouping without keys (one row)
        let few =
            q.limit.is_some_and(|n| n <= FEW_ROWS) || q.group.as_ref().is_some_and(|g| g.keys.is_empty());
        let st = self.statement(q)?;
        self.client.fetch(&st, few, max_rows, out)
    }

    /// The statement of `q`, with the columns its row expressions read
    /// ([`RemoteQuery::row_columns`]) or, without a grouping, those its filter may compare.
    fn statement(&mut self, q: &RemoteQuery) -> Result<sql::Statement, ConnectError> {
        let columns = match q.group.is_none() && !q.filter.is_empty() {
            true => q.own_columns(self.columns(&q.table)?),
            false => q.row_columns(self)?,
        };
        sql::select(q, &columns).map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))
    }

    /// What is at `path`, asked of the server.
    fn ask_list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(match path {
            [] => {
                let a = self.client.run(&sql::catalogs(), MAX_LISTING)?;
                texts(&a, 0)
                    .into_iter()
                    .map(|n| entry(n, "Database", false))
                    .collect()
            }
            [c] => {
                let a = self.client.run(&sql::schemas(c), MAX_LISTING)?;
                texts(&a, 0)
                    .into_iter()
                    .map(|n| entry(n, "Schema", false))
                    .collect()
            }
            [c, s] => match self.client.run(&sql::tables(c, s), MAX_LISTING) {
                Ok(a) => a
                    .rows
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
                    .collect(),
                // No information_schema (hive_metastore): SHOW TABLES, without the kind.
                Err(e) if e.kind == ConnectErrorKind::DataSource => {
                    let a = self.client.run(&sql::show_tables(c, s), MAX_LISTING)?;
                    texts(&a, 1)
                        .into_iter()
                        .map(|n| entry(n, "Table", true))
                        .collect()
                }
                Err(e) => return Err(e),
            },
            _ => {
                return Err(unsupported(
                    "Databricks navigation goes three levels deep (catalog, schema, table)",
                ));
            }
        })
    }
}

impl Source for DbxSource {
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
        let key = (self.client.host.clone(), path.to_vec());
        if let Some(c) = self.columns.lock().ok().and_then(|m| m.get(&key).cloned()) {
            return Ok(c);
        }
        let columns = self.shared(&format!("columns of {path:?}"), |s| {
            Ok(s.client.run(&sql::columns(path), 0)?.columns)
        })?;
        if let Ok(mut m) = self.columns.lock() {
            m.insert(key, columns.clone());
        }
        Ok(columns)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let mut all: Option<RemoteRows> = None;
        self.fetch_chunked(q, max_rows, &mut |mut rows| {
            match &mut all {
                Some(a) => a.rows.append(&mut rows.rows),
                None => all = Some(rows),
            }
            Ok(())
        })?;
        Ok(all.unwrap_or_default())
    }

    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        self.rows(q, max_rows, &mut api::Rows::values(chunk))
    }

    fn fetch_columns(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        out: &mut ColumnChunks<'_>,
    ) -> Result<(), ConnectError> {
        self.rows(q, max_rows, &mut api::Rows::columns(out))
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

    fn folds_fractions(&self) -> bool {
        self.folds_join()
    }

    fn named_within(&mut self, path: &[String]) -> Result<Option<String>, ConnectError> {
        Ok(Some(sql::path(path)))
    }

    fn folds_any_case(&self) -> bool {
        self.folds_upper_key()
    }

    fn folds_products(&self) -> bool {
        true
    }

    /// `UTF8_BINARY` orders by UTF-8 bytes (`UTF8_BINARY_RTRIM` after trimming trailing spaces).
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

    /// A catalog's or a schema's node runs the query there; `EnableFolding` is accepted, and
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
        Ok(Some(Box::new(DbxSource {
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
    fn hosts_and_paths() {
        assert_eq!(
            parse_host("dbc-1a2b.cloud.databricks.com").unwrap(),
            "dbc-1a2b.cloud.databricks.com"
        );
        assert_eq!(
            parse_host(" https://ADB-1.2.azuredatabricks.net/ ").unwrap(),
            "adb-1.2.azuredatabricks.net"
        );
        assert_eq!(parse_host("host.example:8443").unwrap(), "host.example:8443");
        for bad in [
            "",
            "a/b",
            "user@host",
            "http://host",
            "h..x",
            "-a.b",
            "a.b:",
            "a.b:123456",
            "a b",
        ] {
            assert!(parse_host(bad).is_err(), "{bad}");
        }
        assert_eq!(
            parse_warehouse("/sql/1.0/warehouses/abc123def").unwrap(),
            "abc123def"
        );
        assert_eq!(parse_warehouse("/sql/1.0/endpoints/abc").unwrap(), "abc");
        let e = parse_warehouse("/sql/protocolv1/o/123/0123-456-abc").unwrap_err();
        assert!(e.contains("cluster"), "{e}");
        assert!(parse_warehouse("/sql/1.0/warehouses/../x").is_err());
    }

    #[test]
    fn token_is_hidden() {
        let t = Token::new(" dapi-secret ").unwrap();
        assert_eq!(format!("{t:?}"), "Token(***)");
        assert!(Token::new("  ").is_none());
    }
}
