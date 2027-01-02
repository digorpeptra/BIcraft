//! L3: the Salesforce Objects and Salesforce Reports connector of bicraft's Power Query
//! evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["salesforce"]`), it runs the M functions Power BI Desktop
//! writes for Salesforce (Microsoft Learn, *Salesforce Objects*, *Salesforce Reports*,
//! *Salesforce.Data*, *Salesforce.Reports*) over Salesforce's REST API ([`client`]), signed in
//! with an OAuth access token sent as a bearer token:
//!
//! - `Salesforce.Data([loginUrl, options])`: a navigation table of the org's queryable objects
//!   by API name (`Source{[Name = "Account"]}[Data]`); an object's columns and types come from
//!   its describe ([`types`]), its rows from one SOQL `SELECT` of its fields (with `LIMIT` when
//!   the query keeps the first rows), read page after page by `nextRecordsUrl`;
//! - `Salesforce.Reports([loginUrl, options])`: a navigation table of the org's reports by name,
//!   each a table of its detail rows from the Analytics REST API's synchronous run, at most the
//!   2,000 rows Salesforce returns there (Learn's documented limit), tabular reports only.
//!
//! The options are `ApiVersion` (default 29.0, as Learn documents), `Timeout`, and for
//! `Salesforce.Data` `CreateNavigationProperties` (false only: relationship columns are not
//! created); anything else is refused with a reason. The login URL is `https://` on a
//! `salesforce.com` or `cloudforce.com` host (Learn's rule), production's
//! `https://login.salesforce.com` by default; plain `http://` only to a loopback address (tests).
//! Null tests filter locally, everything else runs in the evaluator over the rows read.
//!
//! Every read is bounded in time, responses, bytes and rows. No real Salesforce org has been
//! reached yet: the API is implemented from Salesforce's public developer documentation and
//! tested against the fake server of [`fake`]. See `docs/formats/salesforce.md`.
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
pub mod types;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    Arg, Chunks, ConnectError, ConnectErrorKind, Connector, NavEntry, Pred, RemoteColumn, RemoteQuery,
    RemoteRows, RemoteValue, Source,
};

pub use reply::{read_answer, read_report};

/// The environment variable the engine's default credential provider reads an access token
/// from.
pub const TOKEN_ENV: &str = "BICRAFT_SALESFORCE_TOKEN";

/// The M function of Salesforce Objects.
pub const OBJECTS: &str = "Salesforce.Data";
/// The M function of Salesforce Reports.
pub const REPORTS: &str = "Salesforce.Reports";

/// Production's login URL, used when the call names none (Learn).
pub const DEFAULT_LOGIN: &str = "https://login.salesforce.com";
/// The sandbox login URL.
pub const SANDBOX_LOGIN: &str = "https://test.salesforce.com";
/// The API version used when `ApiVersion` is not given (Learn: 29.0).
pub const DEFAULT_API_VERSION: &str = "29.0";

/// An OAuth access token. Its `Debug` output hides it; it has no `Display`.
#[derive(Clone)]
pub struct Token(Arc<str>);

impl Token {
    /// A token from its text (surrounding blanks removed), printable ASCII only.
    pub fn new(text: &str) -> Result<Self, String> {
        let t = text.trim();
        if t.is_empty() || t.len() > 64 * 1024 || !t.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("the Salesforce access token must be 1 to 65536 printable characters".into());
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

/// Where the token comes from, asked with the login URL's origin ([`key`]) when a call makes its
/// first request (`Err`: why there is none, shown to the user).
pub type TokenProvider = Arc<dyn Fn(&str) -> Result<Token, String> + Send + Sync>;

/// How the connector talks to the API.
#[derive(Debug, Clone)]
pub struct Settings {
    pub connect_timeout: Duration,
    /// Longest time one read may take, from its first request to its last page (the `Timeout`
    /// option overrides it).
    pub command_timeout: Duration,
    /// Longest time one request may take (never past the read's deadline).
    pub request_timeout: Duration,
    /// Largest response read (bytes).
    pub max_response_bytes: u64,
    /// Largest total of one read's responses (bytes).
    pub max_total_bytes: u64,
    /// Most responses one read takes (pages).
    pub max_pages: usize,
    /// Records asked for per page (`Sforce-Query-Options: batchSize`, 200 to 2,000).
    pub batch_size: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            command_timeout: Duration::from_secs(10 * 60),
            request_timeout: Duration::from_secs(120),
            max_response_bytes: 64 << 20,
            max_total_bytes: 1 << 30,
            max_pages: 100_000,
            batch_size: 2000,
        }
    }
}

/// A login URL as requests use it: its origin, lower case, without a trailing `/`. `https://`
/// on `salesforce.com`, `cloudforce.com` or one of their subdomains (a My Domain, a sandbox),
/// or `http(s)://` to a loopback address; no path but `/`, no user, query or fragment.
pub fn login_url(text: &str) -> Result<String, String> {
    let t = text.trim();
    let bad = || {
        format!(
            "`{}` is not a Salesforce login URL: give https://login.salesforce.com, https://test.salesforce.com or \
             your My Domain URL (a salesforce.com or cloudforce.com host)",
            t.chars().take(200).collect::<String>()
        )
    };
    let lower = t.to_ascii_lowercase();
    let (_, rest) = lower.split_once("://").ok_or_else(bad)?;
    let path = rest
        .find(['/', '?', '#'])
        .map_or("", |i| rest.get(i..).unwrap_or(""));
    if !(path.is_empty() || path == "/") || t.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad());
    }
    let origin = reply::origin(&lower, true).ok_or_else(bad)?;
    let authority = origin.split_once("://").map_or("", |(_, a)| a);
    let host = match authority.rfind(':') {
        Some(i) if !authority.ends_with(']') => authority.get(..i).unwrap_or(""),
        _ => authority,
    };
    let salesforce = ["salesforce.com", "cloudforce.com"]
        .iter()
        .any(|d| host == *d || host.strip_suffix(d).is_some_and(|p| p.ends_with('.')));
    let https = origin.starts_with("https://");
    if (https && salesforce) || reply::is_loopback(host) {
        Ok(origin)
    } else {
        Err(bad())
    }
}

/// The key credentials, sign-ins and privacy levels name a login URL by: its origin
/// ([`login_url`]), or the text lower-cased when it is not a login URL.
pub fn key(text: &str) -> String {
    login_url(text).unwrap_or_else(|_| text.trim().trim_end_matches('/').to_ascii_lowercase())
}

/// The OAuth 2.0 authorization and token endpoints of a login URL (Salesforce's web server
/// flow: `/services/oauth2/authorize`, `/services/oauth2/token`).
pub fn oauth_endpoints(login: &str) -> Result<(String, String), String> {
    let o = login_url(login)?;
    Ok((
        format!("{o}/services/oauth2/authorize"),
        format!("{o}/services/oauth2/token"),
    ))
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// `ApiVersion` as the URL writes it (`48` and `"48.0"` are `48.0`).
fn api_version(function: &str, v: &Arg) -> Result<Option<String>, ConnectError> {
    let bad = || {
        unsupported(format!(
            "{function}: ApiVersion must be a version number such as 48 or 54.0"
        ))
    };
    let text = match v {
        Arg::Null => return Ok(None),
        Arg::Number(n) if n.is_finite() && *n >= 1.0 && *n < 1000.0 => {
            if n.fract() == 0.0 {
                format!("{n:.0}.0")
            } else {
                format!("{n:.1}")
            }
        }
        Arg::Text(t) => {
            let t = t.trim();
            match t.split_once('.') {
                None => format!("{t}.0"),
                Some(_) => t.to_string(),
            }
        }
        _ => return Err(bad()),
    };
    let (major, minor) = text.split_once('.').ok_or_else(bad)?;
    let digits = |s: &str, n: usize| !s.is_empty() && s.len() <= n && s.bytes().all(|b| b.is_ascii_digit());
    if digits(major, 3) && digits(minor, 1) && major != "0" {
        Ok(Some(text))
    } else {
        Err(bad())
    }
}

/// The options record of `Salesforce.Data` or `Salesforce.Reports` (Learn: `ApiVersion`,
/// `Timeout`, and `CreateNavigationProperties` for `Salesforce.Data`): the API version.
fn options(
    function: &str,
    fields: &[(String, Arg)],
    settings: &mut Settings,
) -> Result<String, ConnectError> {
    let mut version = DEFAULT_API_VERSION.to_string();
    let objects = function == OBJECTS;
    for (name, v) in fields {
        match name.as_str() {
            "ApiVersion" => {
                if let Some(t) = api_version(function, v)? {
                    version = t;
                }
            }
            "Timeout" => match v {
                Arg::Null => {}
                Arg::Duration(_) => {
                    let d = bicraft_data::wire::duration(function, name, v)?;
                    if d.is_zero() {
                        return Err(unsupported(format!(
                            "{function}: Timeout must be longer than zero"
                        )));
                    }
                    settings.command_timeout = d;
                }
                _ => return Err(unsupported(format!("{function}: Timeout must be a duration"))),
            },
            "CreateNavigationProperties" if objects => match v {
                Arg::Null | Arg::Logical(false) => {}
                Arg::Logical(true) => {
                    return Err(unsupported(format!(
                        "{function}: CreateNavigationProperties = true is not supported by bicraft: it does not \
                         create relationship navigation columns (leave the option out or set it to false)"
                    )));
                }
                _ => {
                    return Err(unsupported(format!(
                        "{function}: CreateNavigationProperties must be a logical"
                    )));
                }
            },
            _ => {
                let known = if objects {
                    "ApiVersion, Timeout, CreateNavigationProperties"
                } else {
                    "ApiVersion, Timeout"
                };
                return Err(unsupported(format!(
                    "{function}: option `{name}` is not supported by bicraft ({known})"
                )));
            }
        }
    }
    Ok(version)
}

/// The Salesforce connector ([`Connector`] named `salesforce`).
pub struct SalesforceConnector {
    token: TokenProvider,
    settings: Settings,
}

impl SalesforceConnector {
    pub fn new(token: TokenProvider, settings: Settings) -> Self {
        Self { token, settings }
    }
}

impl Connector for SalesforceConnector {
    fn name(&self) -> &'static str {
        "salesforce"
    }

    fn handles(&self, function: &str) -> bool {
        function == OBJECTS || function == REPORTS
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if args.len() > 2 {
            return Err(unsupported(format!("{function} takes at most 2 arguments")));
        }
        let login = match args.first() {
            None | Some(Arg::Null) => DEFAULT_LOGIN.to_string(),
            Some(Arg::Text(t)) => login_url(t).map_err(|e| unsupported(format!("{function}: {e}")))?,
            Some(_) => return Err(unsupported(format!("{function}: the login URL must be text"))),
        };
        let mut settings = self.settings.clone();
        let version = match args.get(1) {
            None | Some(Arg::Null) => DEFAULT_API_VERSION.to_string(),
            Some(Arg::Record(fields)) => options(function, fields, &mut settings)?,
            Some(_) => return Err(unsupported(format!("{function}: the options must be a record"))),
        };
        let client = Arc::new(client::Client::new(
            Arc::clone(&self.token),
            &login,
            &version,
            &settings,
        ));
        Ok(Box::new(SfSource {
            client,
            reports: function == REPORTS,
            listing: None,
            cut: None,
            columns: HashMap::new(),
        }))
    }
}

/// The navigation table and reads of one connector call.
struct SfSource {
    client: Arc<client::Client>,
    /// `Salesforce.Reports` rather than `Salesforce.Data`.
    reports: bool,
    /// The objects (name, name) or reports (name, id) listed.
    listing: Option<Vec<(String, String)>>,
    /// What the last report read lacks.
    cut: Option<String>,
    /// An object's fields or a report's (keys, columns), by navigation name.
    columns: HashMap<String, Vec<RemoteColumn>>,
}

/// Receives each row read, with the columns of the rows.
type RowSink<'a> = dyn FnMut(&[RemoteColumn], Vec<RemoteValue>) -> Result<(), ConnectError> + 'a;

/// Most objects or reports listed.
const MAX_LISTING: usize = 100_000;

fn entry(name: String) -> NavEntry {
    NavEntry {
        name,
        kind: "Table".to_string(),
        leaf: true,
        fields: Vec::new(),
    }
}

/// Whether row `row` of `columns` passes `p` (null tests only: nothing else folds here).
fn holds(p: &Pred, columns: &[RemoteColumn], row: &[RemoteValue]) -> Result<bool, ConnectError> {
    let cell = |c: &str| {
        columns
            .iter()
            .position(|x| x.name == c)
            .and_then(|i| row.get(i))
            .ok_or_else(|| unsupported(format!("Salesforce: no column `{c}` to filter on")))
    };
    Ok(match p {
        Pred::IsNull(c) => matches!(cell(c)?, RemoteValue::Null),
        Pred::NotNull(c) => !matches!(cell(c)?, RemoteValue::Null),
        Pred::And(v) => {
            for x in v {
                if !holds(x, columns, row)? {
                    return Ok(false);
                }
            }
            true
        }
        Pred::Or(v) => {
            for x in v {
                if holds(x, columns, row)? {
                    return Ok(true);
                }
            }
            false
        }
        _ => return Err(unsupported("Salesforce: only null tests filter in the connector")),
    })
}

impl SfSource {
    fn listing(&mut self) -> Result<&[(String, String)], ConnectError> {
        if self.listing.is_none() {
            let l = if self.reports {
                self.client
                    .reports(MAX_LISTING)?
                    .into_iter()
                    .map(|(id, name)| (name, id))
                    .collect()
            } else {
                let objects = self.client.objects()?;
                if objects.len() > MAX_LISTING {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("Salesforce: more than {MAX_LISTING} objects"),
                    ));
                }
                objects.into_iter().map(|n| (n.clone(), n)).collect()
            };
            self.listing = Some(l);
        }
        Ok(self.listing.as_deref().unwrap_or_default())
    }

    /// The navigation name of a table path.
    fn name<'p>(&self, path: &'p [String]) -> Result<&'p str, ConnectError> {
        match path {
            [n] => Ok(n),
            _ => Err(unsupported(
                "Salesforce navigation is one level deep (an object or a report by name)",
            )),
        }
    }

    /// A report's id by its name.
    fn report_id(&mut self, name: &str) -> Result<String, ConnectError> {
        self.listing()?
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, id)| id.clone())
            .ok_or_else(|| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("Salesforce: there is no report named `{name}`"),
                )
            })
    }

    fn table_columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let name = self.name(path)?.to_string();
        if let Some(c) = self.columns.get(&name) {
            return Ok(c.clone());
        }
        let cols = if self.reports {
            let id = self.report_id(&name)?;
            reply::report_columns(&self.client.report_describe(&id)?)?.1
        } else {
            if !reply::api_name(&name) {
                return Err(ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("Salesforce: `{name}` is not an object's API name"),
                ));
            }
            self.client
                .fields(&name)?
                .iter()
                .map(|f| types::column(&f.name, &f.ty))
                .collect()
        };
        self.columns.insert(name, cols.clone());
        Ok(cols)
    }

    /// Reads `q`, handing each row to `row`: the columns of the rows.
    fn read(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        row: &mut RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        if !q.sort.is_empty() || q.group.is_some() || !q.joins.is_empty() {
            return Err(unsupported(
                "Salesforce: only column selections, null tests and row limits fold into the connector",
            ));
        }
        let all = self.table_columns(&q.table)?;
        let pick = |names: &[String]| -> Result<Vec<RemoteColumn>, ConnectError> {
            names
                .iter()
                .map(|n| {
                    all.iter()
                        .find(|c| c.name == *n)
                        .cloned()
                        .ok_or_else(|| unsupported(format!("Salesforce: no column `{n}`")))
                })
                .collect()
        };
        let wanted = match &q.columns {
            Some(c) => pick(c)?,
            None => all.clone(),
        };
        // the columns read: those wanted, then those the filter tests
        let mut read = wanted.clone();
        let mut tested = Vec::new();
        fn names(p: &Pred, out: &mut Vec<String>) {
            match p {
                Pred::IsNull(c)
                | Pred::NotNull(c)
                | Pred::Compare { column: c, .. }
                | Pred::AnyCase { column: c, .. }
                | Pred::Among { column: c, .. }
                | Pred::In { column: c, .. } => out.push(c.clone()),
                Pred::Columns { left, right, .. } => out.extend([left.clone(), right.clone()]),
                Pred::And(v) | Pred::Or(v) => v.iter().for_each(|x| names(x, out)),
                Pred::Collated { pred, .. } | Pred::Not(pred) => names(pred, out),
            }
        }
        q.filter.iter().for_each(|p| names(p, &mut tested));
        for t in pick(&tested)? {
            if !read.iter().any(|c| c.name == t.name) {
                read.push(t);
            }
        }
        let limit = q.limit.map(|l| usize::try_from(l).unwrap_or(usize::MAX));
        let keep = limit.unwrap_or(usize::MAX);
        let mut kept = 0usize;
        let width = wanted.len();
        let filter = &q.filter;
        let mut take = |r: Vec<RemoteValue>| -> Result<bool, ConnectError> {
            if kept >= keep {
                return Ok(false);
            }
            for p in filter {
                if !holds(p, &read, &r)? {
                    return Ok(true);
                }
            }
            kept += 1;
            let mut r = r;
            r.truncate(width);
            row(&wanted, r)?;
            Ok(true)
        };
        self.cut = None;
        if self.reports {
            let name = self.name(&q.table)?.to_string();
            let id = self.report_id(&name)?;
            let run = self.client.report_run(&id)?;
            let (_, cols) = reply::report_columns(&run)?;
            let rows = reply::report_rows(&run, &cols, max_rows)?;
            let cut = reply::report_cut(&run, &name, rows.len());
            let index: Vec<usize> = read
                .iter()
                .map(|c| cols.iter().position(|x| x.name == c.name))
                .collect::<Option<_>>()
                .ok_or_else(|| {
                    ConnectError::new(
                        ConnectErrorKind::DataSource,
                        "Salesforce: the report's columns changed since it was described",
                    )
                })?;
            for r in rows {
                let picked = index
                    .iter()
                    .map(|i| r.get(*i).cloned().unwrap_or(RemoteValue::Null))
                    .collect();
                if !take(picked)? {
                    break;
                }
            }
            // (the rows that the query asks for came all the same)
            self.cut = cut.filter(|_| kept < keep);
        } else {
            let object = self.name(&q.table)?.to_string();
            if read.is_empty() {
                return Err(unsupported("Salesforce: a query selects at least one field"));
            }
            let list: Vec<&str> = read.iter().map(|c| c.name.as_str()).collect();
            let mut soql = format!("SELECT {} FROM {object}", list.join(", "));
            if let Some(l) = limit
                && filter.is_empty()
            {
                soql.push_str(&format!(" LIMIT {l}"));
            }
            let stop = ConnectError::new(ConnectErrorKind::Limit, "");
            let r = self.client.query_rows(&soql, &read, max_rows, &mut |r| {
                if take(r)? { Ok(()) } else { Err(stop.clone()) }
            });
            match r {
                Err(e) if e == stop => {}
                other => other?,
            }
        }
        Ok(wanted)
    }
}

impl Source for SfSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        // an object is named by its API name without a listing; a report's name needs one
        Ok(match (path.len(), kind) {
            (0, None | Some("Table")) if !self.reports && reply::api_name(name) => {
                Some(entry(name.to_string()))
            }
            _ => None,
        })
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if !path.is_empty() {
            return Err(unsupported(
                "Salesforce navigation is one level deep (an object or a report by name)",
            ));
        }
        Ok(self.listing()?.iter().map(|(n, _)| entry(n.clone())).collect())
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.table_columns(path)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let mut rows = Vec::new();
        let columns = self.read(q, max_rows, &mut |_, r| {
            rows.push(r);
            Ok(())
        })?;
        Ok(RemoteRows { columns, rows })
    }

    fn cut(&mut self) -> Vec<String> {
        self.cut.iter().cloned().collect()
    }

    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let mut chunks = Chunks::new(chunk);
        let r = self.read(q, max_rows, &mut |cols, row| chunks.row(cols, row));
        chunks.finish(r?)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        if self.reports {
            return Ok(None);
        }
        let object = self.name(&q.table)?.to_string();
        let all = self.table_columns(&q.table)?;
        let list: Vec<&str> = match &q.columns {
            Some(c) => c.iter().map(String::as_str).collect(),
            None => all.iter().map(|c| c.name.as_str()).collect(),
        };
        let mut soql = format!("SELECT {} FROM {object}", list.join(", "));
        if let Some(l) = q.limit
            && q.filter.is_empty()
        {
            soql.push_str(&format!(" LIMIT {l}"));
        }
        Ok(Some(soql))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_options_and_login_urls_are_checked() {
        let c = SalesforceConnector::new(Arc::new(|_| Err("none".into())), Settings::default());
        let open = |f: &str, args: Vec<Arg>| c.open(f, &args).map(|_| ());
        let t = |s: &str| Arg::Text(s.into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert!(open(OBJECTS, vec![]).is_ok());
        assert!(
            open(
                OBJECTS,
                vec![
                    t("https://login.salesforce.com/"),
                    rec(vec![("ApiVersion", Arg::Number(48.0))])
                ]
            )
            .is_ok()
        );
        assert!(
            open(
                REPORTS,
                vec![
                    t("https://acme.my.salesforce.com"),
                    rec(vec![("ApiVersion", t("54.0"))])
                ]
            )
            .is_ok()
        );
        assert!(
            open(
                OBJECTS,
                vec![
                    Arg::Null,
                    rec(vec![("CreateNavigationProperties", Arg::Logical(false))])
                ]
            )
            .is_ok()
        );
        for (f, bad) in [
            (OBJECTS, vec![t("https://login.example.com")]),
            (OBJECTS, vec![t("http://login.salesforce.com")]),
            (OBJECTS, vec![t("https://acme.lightning.force.com")]),
            (OBJECTS, vec![t("https://login.salesforce.com/lightning/page")]),
            (OBJECTS, vec![t("https://evilsalesforce.com")]),
            (
                OBJECTS,
                vec![
                    Arg::Null,
                    rec(vec![("CreateNavigationProperties", Arg::Logical(true))]),
                ],
            ),
            (
                REPORTS,
                vec![
                    Arg::Null,
                    rec(vec![("CreateNavigationProperties", Arg::Logical(false))]),
                ],
            ),
            (OBJECTS, vec![Arg::Null, rec(vec![("ApiVersion", t("v48"))])]),
            (OBJECTS, vec![Arg::Null, rec(vec![("Bogus", Arg::Null)])]),
            (OBJECTS, vec![Arg::Number(1.0)]),
            (OBJECTS, vec![Arg::Null, Arg::Null, Arg::Null]),
        ] {
            assert!(open(f, bad.clone()).is_err(), "{f} {bad:?}");
        }
        assert!(
            c.handles("Salesforce.Data") && c.handles("Salesforce.Reports") && !c.handles("Salesforce.Bogus")
        );
        assert_eq!(
            login_url(" https://Test.Salesforce.com/ ").unwrap(),
            "https://test.salesforce.com"
        );
        assert_eq!(login_url("http://127.0.0.1:9/").unwrap(), "http://127.0.0.1:9");
        assert_eq!(
            oauth_endpoints("https://acme.my.salesforce.com").unwrap().1,
            "https://acme.my.salesforce.com/services/oauth2/token"
        );
        assert_eq!(
            api_version(OBJECTS, &Arg::Number(48.0)).unwrap().as_deref(),
            Some("48.0")
        );
        assert_eq!(api_version(OBJECTS, &t("54")).unwrap().as_deref(), Some("54.0"));
        assert_eq!(format!("{:?}", Token::new(" 00D!secret ").unwrap()), "Token(***)");
        assert!(Token::new(" ").is_err());
    }
}
