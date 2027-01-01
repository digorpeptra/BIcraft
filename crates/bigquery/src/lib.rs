//! L3: the Google BigQuery connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["bigquery"]`), it runs the M function Power BI Desktop writes
//! for Google BigQuery, `GoogleBigQuery.Database([options])` (Microsoft Learn, *Google BigQuery*
//! connector), over the BigQuery REST API v2 ([`client`]), signed in with an OAuth access token
//! sent as a bearer token:
//!
//! - navigation: the projects (`projects.list`), then their datasets (`Kind = "Schema"`,
//!   `datasets.list`), then their tables and views (`"Table"`, `"View"`, `tables.list`); a
//!   table's columns come from its schema (`tables.get`);
//! - the folded query of a table ([`bicraft_data::connect::RemoteQuery`]: columns, row filter,
//!   sort, row limit, grouping, left joins) as one GoogleSQL `SELECT` ([`sql`]), run by
//!   `jobs.query` in the billing project and read page by page with `jobs.getQueryResults`;
//! - BigQuery's types mapped to M types ([`types`]); API errors become catchable
//!   `DataSource.Error`s ("BigQuery: Not found: Table …"), a refused token a credentials error.
//!
//! It also runs `GoogleBigQueryAad.Database(billingProject[, options])` (Learn, *Google BigQuery
//! (Microsoft Entra ID)*) over the same client, when the caller gives it a Microsoft Entra token
//! provider ([`BigQueryConnector::with_entra`]): the Entra token is exchanged for a Google one at
//! Google's Security Token Service ([`sts`]) before the first API request.
//!
//! Every statement is bounded as a whole: one deadline (the command timeout) over the query,
//! its polls and its pages, a cap on the pages, on each response's bytes and on all of them, and
//! the caller's row cap. No real BigQuery project has been reached yet: the API is implemented
//! from Google's public REST reference and tested against the fake server of [`fake`]. See
//! `docs/formats/bigquery.md`.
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
pub mod sts;
pub mod types;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    Arg, Chunks, ConnectError, ConnectErrorKind, Connector, NavEntry, RemoteColumn, RemoteQuery, RemoteRows,
    RemoteType, Source,
};
use bicraft_data::told::{Asks, Told};

pub use reply::read_answer;

/// The environment variable the engine's default credential provider reads the access token
/// from.
pub const TOKEN_ENV: &str = "BICRAFT_BIGQUERY_TOKEN";
/// The environment variable that sends the API's requests elsewhere (tests, private endpoints).
pub const API_ROOT_ENV: &str = "BICRAFT_BIGQUERY_API_ROOT";

/// The M function this connector runs.
pub const FUNCTION: &str = "GoogleBigQuery.Database";

/// The name credentials and privacy levels key every BigQuery call by: the function takes no
/// server, so a session has one BigQuery source.
pub const SOURCE: &str = "GoogleBigQuery";

/// The M function of BigQuery signed in with Microsoft Entra ID.
pub const FUNCTION_AAD: &str = "GoogleBigQueryAad.Database";

/// The one source of every `GoogleBigQueryAad.Database` call (the data source kind Learn names).
pub const SOURCE_AAD: &str = "GoogleBigQueryAad";

/// The environment variable that sends the token exchange elsewhere (tests).
pub const STS_URL_ENV: &str = "BICRAFT_BIGQUERY_STS_URL";

/// The root of Google's BigQuery REST API v2.
pub const DEFAULT_API_ROOT: &str = "https://bigquery.googleapis.com/bigquery/v2/";

/// Google's Security Token Service, where an Entra token is exchanged.
pub const DEFAULT_STS_URL: &str = "https://sts.googleapis.com/v1/token";

/// An OAuth access token. Its `Debug` output hides it; it has no `Display`.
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

    fn text(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(***)")
    }
}

/// Where the token comes from, asked when a source makes its first request (`Err`: why there
/// is none, shown to the user).
pub type TokenProvider = Arc<dyn Fn() -> Result<Token, String> + Send + Sync>;

/// How the connector talks to the API.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The API's root URL, ending with `/`: Google's ([`DEFAULT_API_ROOT`]) unless
    /// `BICRAFT_BIGQUERY_API_ROOT` names another (HTTPS, or plain HTTP on a loopback address).
    pub api_root: String,
    /// The token exchange's URL: Google's STS ([`DEFAULT_STS_URL`]) unless
    /// `BICRAFT_BIGQUERY_STS_URL` names another (HTTPS, or plain HTTP on a loopback address).
    pub sts_url: String,
    pub connect_timeout: Duration,
    /// Longest time one statement may take: the query, its polls and every page of its answer
    /// (the query's `CommandTimeout` overrides it).
    pub command_timeout: Duration,
    /// Longest time one request may take (never past the statement's deadline).
    pub request_timeout: Duration,
    /// Largest response read (bytes).
    pub max_response_bytes: u64,
    /// Largest total of a statement's or a listing's responses (bytes).
    pub max_total_bytes: u64,
    /// Most responses one statement or listing reads (pages and polls).
    pub max_pages: usize,
    /// Rows asked for per page (`maxResults`).
    pub page_rows: u32,
    /// First and longest interval between two polls of a query that has not completed.
    pub poll_initial: Duration,
    pub poll_max: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            api_root: DEFAULT_API_ROOT.to_string(),
            sts_url: DEFAULT_STS_URL.to_string(),
            connect_timeout: Duration::from_secs(15),
            command_timeout: Duration::from_secs(10 * 60),
            request_timeout: Duration::from_secs(120),
            max_response_bytes: 64 << 20,
            max_total_bytes: 1 << 30,
            max_pages: 100_000,
            page_rows: 10_000,
            poll_initial: Duration::from_millis(200),
            poll_max: Duration::from_secs(2),
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_BIGQUERY_API_ROOT` and `BICRAFT_BIGQUERY_STS_URL` applied.
    pub fn from_env() -> Result<Self, String> {
        let mut s = Self::default();
        if let Ok(v) = bicraft_env::var(API_ROOT_ENV)
            && !v.trim().is_empty()
        {
            s.api_root = api_root(&v).map_err(|e| format!("{API_ROOT_ENV}: {e}"))?;
        }
        if let Ok(v) = bicraft_env::var(STS_URL_ENV)
            && !v.trim().is_empty()
        {
            s.sts_url = sts_url(&v).map_err(|e| format!("{STS_URL_ENV}: {e}"))?;
        }
        Ok(s)
    }
}

/// A token exchange URL, checked as [`api_root`] checks a root (no `/` added).
pub fn sts_url(text: &str) -> Result<String, String> {
    let root = api_root(text)?;
    Ok(if text.trim().ends_with('/') {
        root
    } else {
        root.strip_suffix('/').unwrap_or(&root).to_string()
    })
}

/// An API root as requests use it (ending with `/`): `https://…`, or `http://` to a loopback
/// address (`127.0.0.1`, `localhost`, `[::1]`) only; no user, query or fragment.
pub fn api_root(text: &str) -> Result<String, String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        let host = r.split('/').next().unwrap_or(r);
        let loopback = ["127.0.0.1", "localhost", "[::1]"]
            .iter()
            .any(|h| host == *h || host.strip_prefix(h).is_some_and(|p| p.starts_with(':')));
        if !loopback {
            return Err("plain HTTP is allowed to a loopback address only; use https://".into());
        }
        r
    } else {
        return Err("the API root must start with https://".into());
    };
    let host = rest.split('/').next().unwrap_or(rest);
    if host.is_empty()
        || rest.contains(['?', '#', '@'])
        || t.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(format!("`{t}` is not an API root URL"));
    }
    Ok(if t.ends_with('/') {
        t.to_string()
    } else {
        format!("{t}/")
    })
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// What an options record names besides the timeouts.
#[derive(Default)]
struct Named {
    billing: Option<String>,
    audience: Option<String>,
}

/// The options record of `GoogleBigQuery.Database` (Learn: `BillingProject`, `UseStorageApi`,
/// `ConnectionTimeout`, `CommandTimeout`, and `Implementation`), or with `aad` of
/// `GoogleBigQueryAad.Database` (the same without `BillingProject`, with `BYOID_AudienceUri`,
/// which Learn's prose also calls `AudienceUri`).
fn options(fields: &[(String, Arg)], settings: &mut Settings, aad: bool) -> Result<Named, ConnectError> {
    let function = if aad { FUNCTION_AAD } else { FUNCTION };
    let mut named = Named::default();
    let seconds = |name: &str, v: &Arg| -> Result<Option<Duration>, ConnectError> {
        match v {
            Arg::Null => Ok(None),
            Arg::Number(n) if n.fract() == 0.0 && (1.0..=86_400.0).contains(n) => {
                Ok(Some(Duration::from_secs(*n as u64)))
            }
            Arg::Duration(_) => bicraft_data::wire::duration(function, name, v).map(Some),
            _ => Err(unsupported(format!(
                "{function}: {name} must be a duration (or a number of seconds from 1 to 86400)"
            ))),
        }
    };
    for (name, v) in fields {
        match name.as_str() {
            "BillingProject" if !aad => match v {
                Arg::Null => {}
                Arg::Text(t) if t.trim().is_empty() => {}
                Arg::Text(t) if t.len() <= 1024 && !t.chars().any(char::is_control) => {
                    named.billing = Some(t.trim().to_string());
                }
                _ => return Err(unsupported(format!("{function}: BillingProject must be text"))),
            },
            "BYOID_AudienceUri" | "AudienceUri" if aad => match v {
                Arg::Null => {}
                Arg::Text(t) if t.trim().is_empty() => {}
                Arg::Text(t) => named.audience = Some(sts::audience(t).map_err(unsupported)?),
                _ => return Err(unsupported(format!("{function}: {name} must be text"))),
            },
            // The rows are the same through the REST API; the Storage API is not implemented.
            "UseStorageApi" => match v {
                Arg::Null | Arg::Logical(_) => {}
                _ => {
                    return Err(unsupported(format!(
                        "{function}: UseStorageApi must be a logical"
                    )));
                }
            },
            "ConnectionTimeout" => {
                if let Some(d) = seconds(name, v)? {
                    settings.connect_timeout = d;
                }
            }
            "CommandTimeout" => {
                if let Some(d) = seconds(name, v)? {
                    settings.command_timeout = d;
                }
            }
            // Desktop's newer driver; the REST client gives the same rows
            "Implementation" => match v {
                Arg::Null => {}
                Arg::Text(t) if t == "2.0" => {}
                _ => return Err(unsupported(format!("{function}: Implementation must be \"2.0\""))),
            },
            _ => {
                let known = if aad {
                    "BYOID_AudienceUri, UseStorageApi, ConnectionTimeout, CommandTimeout, Implementation"
                } else {
                    "BillingProject, UseStorageApi, ConnectionTimeout, CommandTimeout, Implementation"
                };
                return Err(unsupported(format!(
                    "{function}: option `{name}` is not supported by bicraft ({known})"
                )));
            }
        }
    }
    Ok(named)
}

/// The BigQuery connector ([`Connector`] named `bigquery`).
pub struct BigQueryConnector {
    token: TokenProvider,
    /// The Microsoft Entra token of `GoogleBigQueryAad.Database`, when the caller gives one.
    entra: Option<TokenProvider>,
    settings: Settings,
    told: Option<Told>,
}

impl BigQueryConnector {
    pub fn new(token: TokenProvider, settings: Settings) -> Self {
        Self {
            token,
            entra: None,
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

    /// Also runs `GoogleBigQueryAad.Database`, exchanging the Entra token `entra` gives.
    pub fn with_entra(mut self, entra: TokenProvider) -> Self {
        self.entra = Some(entra);
        self
    }
}

impl Connector for BigQueryConnector {
    fn name(&self) -> &'static str {
        "bigquery"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION || (function == FUNCTION_AAD && self.entra.is_some())
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let mut settings = self.settings.clone();
        let (auth, billing) = if function == FUNCTION_AAD {
            let entra = self.entra.as_ref().ok_or_else(|| {
                unsupported(format!(
                    "{function} needs a Microsoft Entra sign-in, which this caller does not give"
                ))
            })?;
            if args.is_empty() || args.len() > 2 {
                return Err(unsupported(format!(
                    "{function} takes a billing project and an optional options record"
                )));
            }
            let billing = match args.first() {
                Some(Arg::Text(t))
                    if !t.trim().is_empty() && t.len() <= 1024 && !t.chars().any(char::is_control) =>
                {
                    t.trim().to_string()
                }
                _ => {
                    return Err(unsupported(format!(
                        "{function}: billingProject must be a project's text"
                    )));
                }
            };
            let named = match args.get(1) {
                None | Some(Arg::Null) => Named::default(),
                Some(Arg::Record(fields)) => options(fields, &mut settings, true)?,
                Some(_) => return Err(unsupported(format!("{function}: the options must be a record"))),
            };
            let exchange = sts::Exchange {
                url: sts_url(&settings.sts_url).map_err(unsupported)?,
                audience: named.audience,
                billing: billing.clone(),
                connect_timeout: settings.connect_timeout,
                request_timeout: settings.request_timeout,
            };
            (client::Auth::Entra(Arc::clone(entra), exchange), Some(billing))
        } else {
            if args.len() > 1 {
                return Err(unsupported(format!("{function} takes at most 1 argument")));
            }
            let billing = match args.first() {
                None | Some(Arg::Null) => None,
                Some(Arg::Record(fields)) => options(fields, &mut settings, false)?.billing,
                Some(_) => return Err(unsupported(format!("{function}: the options must be a record"))),
            };
            (client::Auth::Google(Arc::clone(&self.token)), billing)
        };
        settings.api_root = api_root(&settings.api_root).map_err(unsupported)?;
        let client = client::Client::new(auth, &settings);
        Ok(Box::new(BqSource {
            client: Arc::new(client),
            billing,
            listings: HashMap::new(),
            tables: HashMap::new(),
            told: self.told.as_ref().map(|t| t.of_call(function, args)),
        }))
    }
}

/// The navigation tree and queries of one connector call.
struct BqSource {
    client: Arc<client::Client>,
    /// The project queries run in: the `BillingProject` option, else the first project listed.
    billing: Option<String>,
    listings: HashMap<Vec<String>, Vec<NavEntry>>,
    /// Columns of a table by its path.
    tables: HashMap<Vec<String>, Vec<RemoteColumn>>,
    /// What the server said to the other sources of the question ([`BqSource::shared`]).
    told: Option<Asks>,
}

/// Most navigation entries listed.
const MAX_LISTING: usize = 100_000;

fn entry(name: String, kind: &str, leaf: bool) -> NavEntry {
    NavEntry {
        name,
        kind: kind.to_string(),
        leaf,
        fields: Vec::new(),
    }
}

impl BqSource {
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
        let Ok(account) = self.client.account() else {
            return ask(self);
        };
        told.ask(&account, what, || ask(self))
    }

    /// The billing project: the option's, else the first project the token can list (Learn's
    /// default).
    fn billing(&mut self) -> Result<String, ConnectError> {
        if let Some(b) = &self.billing {
            return Ok(b.clone());
        }
        let projects = self.list(&[])?;
        let first = projects.first().map(|e| e.name.clone()).ok_or_else(|| {
            ConnectError::new(
                ConnectErrorKind::DataSource,
                "BigQuery: the token lists no project to run queries in; set BillingProject",
            )
        })?;
        self.billing = Some(first.clone());
        Ok(first)
    }

    /// The `[project, dataset, table]` of a path.
    fn table<'p>(&self, path: &'p [String]) -> Result<(&'p str, &'p str, &'p str), ConnectError> {
        match path {
            [p, d, t] => Ok((p, d, t)),
            _ => Err(unsupported("a BigQuery table is project.dataset.table")),
        }
    }

    fn table_columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        if let Some(c) = self.tables.get(path) {
            return Ok(c.clone());
        }
        let (p, d, t) = self.table(path)?;
        let cols = self.shared(&format!("columns of {path:?}"), |s| {
            s.client.table_columns(p, d, t)
        })?;
        self.tables.insert(path.to_vec(), cols.clone());
        Ok(cols)
    }

    /// What is at `path`, asked of the server.
    fn ask_list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(match path {
            [] => self
                .client
                .projects(MAX_LISTING)?
                .into_iter()
                .map(|n| entry(n, "Database", false))
                .collect(),
            [p] => self
                .client
                .datasets(p, MAX_LISTING)?
                .into_iter()
                .map(|n| entry(n, "Schema", false))
                .collect(),
            [p, d] => self
                .client
                .tables(p, d, MAX_LISTING)?
                .into_iter()
                .map(|(n, view)| entry(n, if view { "View" } else { "Table" }, true))
                .collect(),
            _ => {
                return Err(unsupported(
                    "BigQuery navigation goes three levels deep (project, dataset, table)",
                ));
            }
        })
    }

    /// The statement of a folded query, with the tables it joins.
    fn select(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        let cols = self.table_columns(&q.table)?;
        let (p, d, t) = self.table(&q.table)?;
        let name = sql::path(&[p, d, t]);
        let mut joined = Vec::with_capacity(q.joins.len());
        for j in &q.joins {
            let c = self.table_columns(&j.table)?;
            let (p, d, t) = self.table(&j.table)?;
            joined.push((sql::path(&[p, d, t]), c));
        }
        sql::select(q, &name, &cols, &joined).map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))
    }
}

impl Source for BqSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(match (path.len(), kind) {
            (0, None | Some("Database")) => Some(entry(name.to_string(), "Database", false)),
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
        self.table_columns(path)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let text = self.select(q)?;
        let billing = self.billing()?;
        let mut rows = Vec::new();
        let columns = self.client.query(&billing, &text, max_rows, &mut |_, r| {
            rows.push(r);
            Ok(())
        })?;
        Ok(RemoteRows { columns, rows })
    }

    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let text = self.select(q)?;
        let billing = self.billing()?;
        let mut chunks = Chunks::new(chunk);
        let r = self
            .client
            .query(&billing, &text, max_rows, &mut |cols, row| chunks.row(cols, row));
        chunks.finish(r?)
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

    /// A `STRING` without a collation compares by its UTF-8 bytes (code points).
    fn folds_text_order(&self) -> bool {
        true
    }

    fn folds_join(&self) -> bool {
        true
    }

    /// Not two `FLOAT64` keys: no `NaN` is equal to another there (GoogleSQL reference, *Data types*, *Floating
    /// point semantics*), which the evaluator takes for one key.
    fn joins_types(&self, a: RemoteType, b: RemoteType) -> bool {
        (a, b) != (RemoteType::Double, RemoteType::Double)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_options_and_roots_are_checked() {
        let c = BigQueryConnector::new(Arc::new(|| Err("none".into())), Settings::default());
        let open = |args: Vec<Arg>| c.open(FUNCTION, &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert!(open(vec![]).is_ok());
        assert!(open(vec![Arg::Null]).is_ok());
        assert!(
            open(vec![rec(vec![
                ("BillingProject", t("bill-1")),
                ("UseStorageApi", Arg::Logical(false)),
                ("CommandTimeout", Arg::Number(60.0)),
                ("Implementation", t("2.0")),
            ])])
            .is_ok()
        );
        for bad in [
            vec![t("project")],
            vec![rec(vec![("Bogus", Arg::Null)])],
            vec![rec(vec![("BillingProject", Arg::Number(1.0))])],
            vec![rec(vec![("CommandTimeout", Arg::Number(0.0))])],
            vec![rec(vec![("Implementation", t("3.0"))])],
            vec![Arg::Null, Arg::Null],
        ] {
            assert!(open(bad.clone()).is_err(), "{bad:?}");
        }
        assert!(c.handles("GoogleBigQuery.Database") && !c.handles("GoogleBigQueryAad.Database"));
        assert_eq!(
            api_root("https://bq.example.com/v2").unwrap(),
            "https://bq.example.com/v2/"
        );
        assert!(api_root("http://127.0.0.1:9050/bigquery/v2/").is_ok());
        assert!(api_root("http://localhost:1").is_ok());
        for bad in [
            "http://bq.example.com/",
            "http://127.0.0.1.evil.com/",
            "ftp://x/",
            "https://",
            "https://u@h/",
            "https://h/?a",
        ] {
            assert!(api_root(bad).is_err(), "{bad}");
        }
        assert_eq!(
            format!("{:?}", Token::new(" ya29.secret ").unwrap()),
            "Token(***)"
        );
        assert!(Token::new(" ").is_none());
    }
}
