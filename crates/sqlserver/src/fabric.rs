//! Microsoft Fabric's Warehouse, Lakehouse, SQL database and SQL analytics endpoint entries of the
//! SQL Server connector.
//!
//! `Fabric.Warehouse(options?)`, `Lakehouse.Contents(options?)` and `FabricSql.Contents(options?)`
//! (Microsoft Learn, Power Query *Warehouse*, *Lakehouse* and *SQL database in Fabric* connectors)
//! list the workspaces and the items the signed-in account reaches through the Fabric REST API,
//! then read an item's tables over the TDS endpoint the API names, as `Sql.Database` reads a
//! database; `OneLake.SqlAnalytics(workspace, database, artifactType, options?)` (*Fabric SQL
//! analytics endpoint*) names the workspace id, the item and its type, and reads that item's
//! database the same way:
//!
//! - workspaces: `GET {api}/workspaces`; items: `GET {api}/workspaces/{id}/warehouses`,
//!   `…/lakehouses` or `…/sqlDatabases`, each later page asked with the previous page's
//!   `continuationToken` (Learn, Fabric REST API *Pagination*), every listing bounded in pages,
//!   bytes, entries and time;
//! - a warehouse's endpoint is its `properties.connectionString`, a lakehouse's
//!   `properties.sqlEndpointProperties.connectionString` (refused while its `provisioningStatus`
//!   is not `Success`), a SQL database's `properties.serverFqdn`; the database is a warehouse's or
//!   lakehouse's name (Learn, *Connect to Fabric Data Warehouse*: the item name as the initial
//!   catalog), a SQL database's `properties.databaseName` (Learn, *Get SQL Database*);
//! - the REST token is the credential the provider gives for [`API_HOST`], the endpoint's the one
//!   it gives for the endpoint's host: Microsoft Entra tokens only (Fabric takes no SQL Server or
//!   Windows login).
//!
//! The navigation columns (`Name`, `Data`, `workspaceId` / `warehouseId` / `lakehouseId`, `Kind`)
//! are BIcraft's own, keyed by the REST API's ids; Desktop's Navigator was not compared. An
//! endpoint host must be under `fabric.microsoft.com` (or, for tests, the configured API's own
//! loopback host), so a token never goes elsewhere. See `docs/formats/fabric.md`.
//!
//! The REST client (`Client`, described by a `RestApi`) and the Microsoft-Entra-only SQL
//! source (`entra_source`) also serve the Azure Synapse Analytics workspace entry
//! ([`crate::synapse`]), whose Azure Resource Manager listings page by `nextLink`.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, ForeignKey, NativeQuery, NavEntry, RemoteColumn, RemoteQuery,
    RemoteRows, Source,
};
use bicraft_data::told::Told;
use rustls::ClientConfig;
use serde_json::Value;

use crate::{
    Credential, CredentialProvider, Password, Pool, Settings, SqlServerConnector, SqlSource, server,
};

/// The Fabric REST API's base URL (Learn, Fabric REST API).
pub const API: &str = "https://api.fabric.microsoft.com/v1";
/// The name the credential provider is asked with for the REST API's token.
pub const API_HOST: &str = "api.fabric.microsoft.com";
/// The M function of the Warehouse connector.
pub const WAREHOUSE: &str = "Fabric.Warehouse";
/// The M function of the Lakehouse connector.
pub const LAKEHOUSE: &str = "Lakehouse.Contents";
/// The M function of the SQL database in Fabric connector.
pub const FABRIC_SQL: &str = "FabricSql.Contents";
/// The M function of the Fabric SQL analytics endpoint connector.
pub const SQL_ANALYTICS: &str = "OneLake.SqlAnalytics";
/// The domain every Fabric SQL endpoint is under.
pub const DOMAIN: &str = "fabric.microsoft.com";

const PRODUCT: &str = "Microsoft Fabric";
/// Most responses of one listing.
pub const MAX_PAGES: usize = 1000;
/// Largest response read (bytes).
pub const MAX_RESPONSE_BYTES: u64 = 16 << 20;
/// Largest listing read, all its pages together (bytes).
pub const MAX_LISTING_BYTES: u64 = 256 << 20;
/// Most entries of one listing.
pub const MAX_ENTRIES: usize = 100_000;
/// Longest wait for one response.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// Longest continuation token or id taken (characters).
const MAX_TOKEN: usize = 4096;
const MAX_NAME: usize = 1024;

/// What `Fabric.Warehouse`, `Lakehouse.Contents` and `FabricSql.Contents` list in a workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Warehouse,
    Lakehouse,
    SqlDatabase,
}

impl ItemKind {
    fn collection(self) -> &'static str {
        match self {
            Self::Warehouse => "warehouses",
            Self::Lakehouse => "lakehouses",
            Self::SqlDatabase => "sqlDatabases",
        }
    }

    /// The `Kind` of the item's navigation entry (the REST API's item type).
    pub fn kind(self) -> &'static str {
        match self {
            Self::Warehouse => "Warehouse",
            Self::Lakehouse => "Lakehouse",
            Self::SqlDatabase => "SQLDatabase",
        }
    }

    /// The item kind in a sentence.
    fn noun(self) -> &'static str {
        match self {
            Self::Warehouse => "warehouse",
            Self::Lakehouse => "lakehouse",
            Self::SqlDatabase => "SQL database",
        }
    }

    /// The navigation column holding the item's id.
    pub fn id_field(self) -> &'static str {
        self.id_fields().first().copied().unwrap_or_default()
    }

    /// The same, as the fields of a list of items.
    fn id_fields(self) -> &'static [&'static str] {
        match self {
            Self::Warehouse => &["warehouseId"],
            Self::Lakehouse => &["lakehouseId"],
            Self::SqlDatabase => &["sqlDatabaseId"],
        }
    }

    fn function(self) -> &'static str {
        match self {
            Self::Warehouse => WAREHOUSE,
            Self::Lakehouse => LAKEHOUSE,
            Self::SqlDatabase => FABRIC_SQL,
        }
    }
}

/// A workspace of the listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub id: String,
    pub name: String,
}

/// A warehouse, lakehouse or SQL database of a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub name: String,
    /// The SQL connection string: the endpoint's host (`,port` allowed).
    pub endpoint: Option<String>,
    /// The database on the endpoint: the item's name, a SQL database's `databaseName`.
    pub database: Option<String>,
    /// A lakehouse's SQL analytics endpoint `provisioningStatus`.
    pub status: Option<String>,
}

/// One page of a listing.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub values: Vec<Value>,
    /// `continuationToken`: absent or null on the last page.
    pub continuation: Option<String>,
}

/// An id the REST API gave, safe in a URL path: 1 to 4096 ASCII letters, digits and `-`.
fn id(text: &str) -> Option<String> {
    (!text.is_empty()
        && text.len() <= MAX_TOKEN
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    .then(|| text.to_string())
}

fn name(text: &str) -> Option<String> {
    (!text.trim().is_empty() && text.chars().count() <= MAX_NAME).then(|| text.to_string())
}

/// A listing page: an object whose `value` is an array, with an optional `continuationToken`.
pub fn page(bytes: &[u8]) -> Result<Page, String> {
    read_page(bytes, PRODUCT, Next::Continuation)
}

/// A listing page of `product`: an object whose `value` is an array, with the optional field
/// naming the next page (`continuationToken` or `nextLink`, as `next` says) in `continuation`.
pub(crate) fn read_page(bytes: &[u8], product: &str, next: Next) -> Result<Page, String> {
    let v: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("{product}: the answer is not JSON ({e})"))?;
    let Some(values) = v.get("value").and_then(Value::as_array) else {
        return Err(format!("{product}: the answer has no `value` list"));
    };
    let (field, what) = match next {
        Next::Continuation => ("continuationToken", "continuation token"),
        Next::Link => ("nextLink", "next page's link"),
    };
    let continuation = match v.get(field) {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if t.is_empty() => None,
        Some(Value::String(t)) if t.len() <= MAX_TOKEN => Some(t.clone()),
        Some(_) => return Err(format!("{product}: the {what} is not usable")),
    };
    Ok(Page {
        values: values.clone(),
        continuation,
    })
}

fn text_of<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str)
}

/// A workspace of the `List Workspaces` answer (`id`, `displayName`); `None` without them.
pub fn workspace(v: &Value) -> Option<Workspace> {
    Some(Workspace {
        id: id(text_of(v, "id")?)?,
        name: name(text_of(v, "displayName")?)?,
    })
}

/// A warehouse, lakehouse or SQL database of the `List Warehouses` / `List Lakehouses` / `List
/// SQL Databases` answer (`id`, `displayName`, the SQL endpoint in `properties`); `None` without
/// an id or a name.
pub fn item(kind: ItemKind, v: &Value) -> Option<Item> {
    let props = v.get("properties");
    let display = name(text_of(v, "displayName")?)?;
    let (endpoint, status, database) = match kind {
        ItemKind::Warehouse => (
            props.and_then(|p| text_of(p, "connectionString")),
            None,
            Some(display.clone()),
        ),
        ItemKind::Lakehouse => {
            let sql = props.and_then(|p| p.get("sqlEndpointProperties"));
            (
                sql.and_then(|s| text_of(s, "connectionString")),
                sql.and_then(|s| text_of(s, "provisioningStatus")),
                Some(display.clone()),
            )
        }
        // `connectionString` is a whole ADO.NET string; `serverFqdn` the host and port alone
        ItemKind::SqlDatabase => (
            props.and_then(|p| text_of(p, "serverFqdn")),
            None,
            props
                .and_then(|p| text_of(p, "databaseName"))
                .filter(|d| !d.trim().is_empty() && d.chars().count() <= 128)
                .map(str::to_string),
        ),
    };
    Some(Item {
        id: id(text_of(v, "id")?)?,
        name: display,
        database,
        endpoint: endpoint
            .filter(|e| !e.trim().is_empty() && e.len() <= MAX_NAME)
            .map(|e| e.trim().to_string()),
        status: status.map(|s| s.chars().take(64).collect()),
    })
}

/// The error of an HTTP error status: the API's `errorCode` and `message` when it gave them;
/// 401 and 403 are credentials errors, 429 a network one (the API throttled the caller).
pub fn api_error(status: u16, body: &[u8]) -> ConnectError {
    let v: Option<Value> = serde_json::from_slice(body).ok();
    let field = |k: &str| {
        v.as_ref()
            .and_then(|v| text_of(v, k))
            .map(|t| t.chars().take(300).collect::<String>())
    };
    let what = match (field("errorCode"), field("message")) {
        (Some(c), Some(m)) => format!("{c}: {m}"),
        (Some(c), None) => c,
        (None, Some(m)) => m,
        (None, None) => format!("HTTP {status}"),
    };
    let kind = match status {
        401 | 403 => ConnectErrorKind::Credentials,
        429 => ConnectErrorKind::Network,
        _ => ConnectErrorKind::DataSource,
    };
    let hint = match status {
        401 | 403 => {
            " (sign in to api.fabric.microsoft.com with an account that can read the workspace: Data \
             source settings › Sign in…, source.sign_in {kind: sqlserver, server: api.fabric.microsoft.com})"
        }
        _ => "",
    };
    ConnectError::new(kind, format!("{PRODUCT}: {what}{hint}"))
}

pub(crate) fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// A REST API the listings are read from: its product name, the name its token is asked with,
/// the domain its SQL endpoints are under, how it pages and how it writes its errors.
pub(crate) struct RestApi {
    pub(crate) product: &'static str,
    /// The name the credential provider is asked with for the API's token.
    pub(crate) token_name: &'static str,
    /// The domain every SQL endpoint the API names must be under.
    pub(crate) domain: &'static str,
    pub(crate) next: Next,
    /// The error of an HTTP error status and its body.
    pub(crate) error: fn(u16, &[u8]) -> ConnectError,
    /// How to sign in, shown when the credential is not a Microsoft Entra token.
    pub(crate) sign_in: &'static str,
}

/// How a listing names its next page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Next {
    /// `continuationToken`, sent back as `?continuationToken=` (the Fabric REST API).
    Continuation,
    /// `nextLink`, the whole URL of the next page (Azure Resource Manager).
    Link,
}

/// The Fabric REST API.
const FABRIC: RestApi = RestApi {
    product: PRODUCT,
    token_name: API_HOST,
    domain: DOMAIN,
    next: Next::Continuation,
    error: api_error,
    sign_in: "sign in to api.fabric.microsoft.com (Data source settings › Sign in…, source.sign_in \
              {kind: sqlserver, server: api.fabric.microsoft.com})",
};

/// The host of an `http://` base URL when it is a loopback address (a test server).
fn loopback_host(base: &str) -> Option<String> {
    let rest = base.strip_prefix("http://")?;
    let host_port = rest.split('/').next()?;
    let host = match host_port.rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() => h,
        _ => host_port,
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    matches!(host, "127.0.0.1" | "localhost" | "::1").then(|| host.to_string())
}

/// A REST API (the Fabric REST API, Azure Resource Manager) as one connector call reaches it.
pub(crate) struct Client {
    api: &'static RestApi,
    agent: ureq::Agent,
    base: String,
    /// The test server's host when the base is a loopback `http://` URL.
    loopback: Option<String>,
    credentials: CredentialProvider,
    token: Mutex<Option<Password>>,
    timeout: Duration,
    /// What the API said to the other sources of the question.
    told: Option<Told>,
}

impl Client {
    /// The client of `api` at `base` (`https://`, or `http://` to a loopback test server).
    pub(crate) fn new(
        api: &'static RestApi,
        base: &str,
        settings: &Settings,
        credentials: CredentialProvider,
    ) -> Result<Self, ConnectError> {
        let product = api.product;
        let base = base.trim().trim_end_matches('/').to_string();
        let loopback = loopback_host(&base);
        if loopback.is_none() && !base.starts_with("https://") {
            return Err(unsupported(format!(
                "{product}: the REST API must be reached over https (`{}`)",
                base.chars().take(80).collect::<String>()
            )));
        }
        let agent = bicraft_data::reach::http_agent(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .max_redirects(0)
                .proxy(None)
                .timeout_connect(Some(settings.connect_timeout))
                .user_agent(concat!("bicraft/", env!("CARGO_PKG_VERSION")))
                .build(),
        );
        Ok(Self {
            api,
            agent,
            base,
            loopback,
            credentials,
            token: Mutex::new(None),
            timeout: settings.command_timeout,
            told: None,
        })
    }

    /// The client asking for a listing only when `told` does not say.
    pub(crate) fn with_told(mut self, told: Option<Told>) -> Self {
        self.told = told;
        self
    }

    fn token(&self) -> Result<Password, ConnectError> {
        let mut slot = match self.token.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        };
        if let Some(t) = slot.as_ref() {
            return Ok(t.clone());
        }
        let refused = |why: String| ConnectError::new(ConnectErrorKind::Credentials, why);
        let token = match (self.credentials)(self.api.token_name).map_err(refused)? {
            Credential::AccessToken(t) => t,
            _ => {
                return Err(refused(format!(
                    "{} signs in with a Microsoft Entra ID account only: {}",
                    self.api.product, self.api.sign_in
                )));
            }
        };
        *slot = Some(token.clone());
        Ok(token)
    }

    /// Every entry of the listing at `path` (under the base URL): what another source of the same question was answered with
    /// the same token, else what the API says.
    pub(crate) fn list(&self, path: &str) -> Result<Vec<Value>, ConnectError> {
        let Some(told) = &self.told else {
            return self.ask_list(path);
        };
        let key = told.key(&(self.api.product, &self.base, self.token()?.text()));
        told.ask(key, path, || self.ask_list(path))
    }

    /// The same, asked of the API page after page.
    fn ask_list(&self, path: &str) -> Result<Vec<Value>, ConnectError> {
        let product = self.api.product;
        let token = self.token()?;
        let deadline = Instant::now() + self.timeout;
        let (mut pages, mut bytes) = (0usize, 0u64);
        let mut out = Vec::new();
        let mut continuation: Option<String> = None;
        loop {
            pages = pages.saturating_add(1);
            if pages > MAX_PAGES {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{product}: the listing takes more than {MAX_PAGES} pages"),
                ));
            }
            let url = match (&continuation, self.api.next) {
                (Some(c), Next::Continuation) => {
                    format!(
                        "{}{path}?continuationToken={}",
                        self.base,
                        bicraft_env::encode::url_part(c)
                    )
                }
                // the next page's link goes nowhere but the API's own base: the token follows it
                (Some(link), Next::Link) => {
                    if !link
                        .get(..self.base.len().saturating_add(1))
                        .is_some_and(|p| p.eq_ignore_ascii_case(&format!("{}/", self.base)))
                    {
                        return Err(ConnectError::new(
                            ConnectErrorKind::DataSource,
                            format!(
                                "{product}: the next page's link leaves {}; bicraft sends no token there",
                                self.base
                            ),
                        ));
                    }
                    link.clone()
                }
                (None, _) => format!("{}{path}", self.base),
            };
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(net(format!(
                    "{product}: the listing did not finish within its timeout ({} s)",
                    self.timeout.as_secs()
                )));
            }
            let room = MAX_LISTING_BYTES.saturating_sub(bytes).min(MAX_RESPONSE_BYTES);
            let body = self.get(&url, &token, left.min(REQUEST_TIMEOUT), room)?;
            bytes = bytes.saturating_add(u64::try_from(body.len()).unwrap_or(u64::MAX));
            let p = read_page(&body, product, self.api.next)
                .map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))?;
            if out.len().saturating_add(p.values.len()) > MAX_ENTRIES {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{product}: the listing has more than {MAX_ENTRIES} entries"),
                ));
            }
            out.extend(p.values);
            match p.continuation {
                // a token that does not move would page forever
                Some(next) if continuation.as_ref() != Some(&next) => continuation = Some(next),
                Some(_) => {
                    let what = match self.api.next {
                        Next::Continuation => "continuation token",
                        Next::Link => "next page's link",
                    };
                    return Err(ConnectError::new(
                        ConnectErrorKind::DataSource,
                        format!("{product}: the listing gave the same {what} twice"),
                    ));
                }
                None => return Ok(out),
            }
        }
    }

    fn get(
        &self,
        url: &str,
        token: &Password,
        timeout: Duration,
        limit: u64,
    ) -> Result<Vec<u8>, ConnectError> {
        let product = self.api.product;
        if limit == 0 {
            return Err(too_large(product));
        }
        let redact = |t: String| bicraft_data::remote_sql::redact(t, Some(token.text()));
        let failed = |e: ureq::Error| match e {
            ureq::Error::Timeout(_) => net(format!(
                "{product}: the request did not finish within its timeout ({} s)",
                timeout.as_secs()
            )),
            ureq::Error::BodyExceedsLimit(_) => too_large(product),
            e => net(redact(format!(
                "{product}: the request to {} failed: {}",
                url.split('?').next().unwrap_or(""),
                e.to_string().chars().take(300).collect::<String>()
            ))),
        };
        let resp = self
            .agent
            .get(url)
            .config()
            .timeout_global(Some(timeout))
            .https_only(self.loopback.is_none())
            .build()
            .header("Authorization", &format!("Bearer {}", token.text()))
            .header("Accept", "application/json")
            .call()
            .map_err(failed)?;
        let status = resp.status().as_u16();
        let body = resp
            .into_body()
            .into_with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(failed)?;
        if !(200..300).contains(&status) {
            let mut e = (self.api.error)(status, &body);
            e.message = redact(e.message);
            return Err(e);
        }
        Ok(body)
    }

    /// Whether `host` (an endpoint the API named) may receive a token: under the API's domain,
    /// or the test server's own host.
    pub(crate) fn endpoint_allowed(&self, host: &str) -> bool {
        let h = host.trim_end_matches('.').to_ascii_lowercase();
        h.strip_suffix(self.api.domain)
            .is_some_and(|sub| sub.ends_with('.') && sub.len() > 1)
            || self.loopback.as_deref() == Some(h.as_str())
    }
}

fn too_large(product: &str) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Limit,
        format!("{product}: the answer is larger than the connector reads"),
    )
}

/// A SQL endpoint a REST API named, and what to open there.
pub(crate) struct EntraEndpoint {
    pub(crate) server: server::Server,
    /// The endpoint as the API gave it (the server text credentials are asked with).
    pub(crate) text: String,
    /// The database to log in to; `None`: the endpoint's databases first, as `Sql.Databases`
    /// lists them.
    pub(crate) database: Option<String>,
    pub(crate) hierarchical: bool,
}

/// The source of a database on an endpoint of `product`, read as `Sql.Database` (or, without a
/// database, `Sql.Databases`) reads it, logged in with a Microsoft Entra token only: a SQL Server
/// or Windows login the provider gives is refused, never sent; the refusal asks to sign in to
/// `sign_in` (the server whose credential serves the endpoint).
pub(crate) fn entra_source(
    e: EntraEndpoint,
    settings: &Settings,
    credentials: &CredentialProvider,
    (tls, pool, told): (&Arc<ClientConfig>, &Pool, &Option<Told>),
    (product, sign_in): (&'static str, String),
) -> SqlSource {
    let base = Arc::clone(credentials);
    let credentials: CredentialProvider = Arc::new(move |server: &str| match base(server)? {
        c @ Credential::AccessToken(_) => Ok(c),
        _ => Err(format!(
            "{product}: `{server}` signs in with a Microsoft Entra ID account only, not a SQL Server \
             or Windows login: sign in to it (Data source settings › Sign in…, source.sign_in \
             {{kind: sqlserver, server: {sign_in}}})"
        )),
    });
    SqlSource {
        server: e.server,
        server_text: e.text,
        all: e.database.is_none(),
        database: e.database,
        query: None,
        prelude: String::new(),
        fold: false,
        hierarchical: e.hierarchical,
        dataverse: false,
        settings: settings.clone(),
        credentials,
        tls: Arc::clone(tls),
        conn: None,
        pool: pool.clone(),
        key: None,
        told: told.clone(),
        listings: HashMap::new(),
        tables: HashMap::new(),
        keys: HashMap::new(),
    }
}

impl SqlServerConnector {
    /// `Fabric.Warehouse(options?)`, `Lakehouse.Contents(options?)` or
    /// `FabricSql.Contents(options?)`.
    pub(crate) fn open_fabric(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let kind = match function {
            WAREHOUSE => ItemKind::Warehouse,
            FABRIC_SQL => ItemKind::SqlDatabase,
            _ => ItemKind::Lakehouse,
        };
        if args.len() > 1 {
            return Err(unsupported(format!("{function} takes at most 1 argument")));
        }
        let mut hierarchical = false;
        match args.first() {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                for (name, v) in fields {
                    match (kind, name.as_str(), v) {
                        (_, "HierarchicalNavigation", Arg::Logical(b)) => hierarchical = *b,
                        (_, "HierarchicalNavigation", Arg::Null) => {}
                        // V-Order compresses what is written; bicraft only reads
                        (ItemKind::Lakehouse, "EnableVorder", Arg::Logical(_) | Arg::Null) => {}
                        (ItemKind::Lakehouse, "OutputMetadataRefresh", Arg::Logical(false) | Arg::Null) => {}
                        (ItemKind::Lakehouse, "OutputMetadataRefresh", _) => {
                            return Err(unsupported(format!(
                                "{function}: OutputMetadataRefresh = true is not supported by bicraft (it \
                                 does not ask the SQL analytics endpoint to synchronize its metadata; \
                                 the tables are read as the endpoint has them): set it to false"
                            )));
                        }
                        _ => {
                            let takes = match kind {
                                ItemKind::Warehouse | ItemKind::SqlDatabase => "HierarchicalNavigation",
                                ItemKind::Lakehouse => {
                                    "HierarchicalNavigation, EnableVorder and OutputMetadataRefresh = false"
                                }
                            };
                            return Err(unsupported(format!(
                                "{function}: option `{name}` is not supported by bicraft (it takes {takes})"
                            )));
                        }
                    }
                }
            }
            Some(_) => return Err(unsupported(format!("{function}: the options must be a record"))),
        }
        self.fabric_source(kind, hierarchical, None, self.settings.clone())
    }

    /// `OneLake.SqlAnalytics(workspace, database, artifactType, options?)` (Learn, *Fabric SQL
    /// analytics endpoint*): the database of the item `database` of type `artifactType` (a
    /// lakehouse or a warehouse) in the workspace whose id is `workspace`, its endpoint found
    /// through the REST API as the Lakehouse and Warehouse entries find it. Learn's one option,
    /// `ConnectionTimeout`, is a duration or a number of seconds (0: the connector's own bound).
    pub(crate) fn open_sql_analytics(&self, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let f = SQL_ANALYTICS;
        if args.len() > 4 {
            return Err(unsupported(format!("{f} takes at most 4 arguments")));
        }
        let text = |i: usize, what: &str| match args.get(i) {
            Some(Arg::Text(t)) => Ok(t.trim().to_string()),
            _ => Err(unsupported(format!("{f}: the {what} must be text"))),
        };
        let workspace = text(0, "workspace id")?;
        let workspace = id(&workspace).ok_or_else(|| {
            unsupported(format!(
                "{f}: the workspace must be a workspace id (letters, digits and -), not `{}`",
                workspace.chars().take(80).collect::<String>()
            ))
        })?;
        let database = text(1, "database name")?;
        if database.is_empty() || database.chars().count() > 128 {
            return Err(unsupported(format!(
                "{f}: the database name must be 1 to 128 characters"
            )));
        }
        let artifact = text(2, "item type")?;
        let kind = match artifact.to_ascii_lowercase().as_str() {
            "lakehouse" => ItemKind::Lakehouse,
            "warehouse" => ItemKind::Warehouse,
            _ => {
                return Err(unsupported(format!(
                    "{f}: item type `{}` is not supported by bicraft (it reads the SQL analytics \
                     endpoint of a Lakehouse or a Warehouse)",
                    artifact.chars().take(80).collect::<String>()
                )));
            }
        };
        let mut settings = self.settings.clone();
        match args.get(3) {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                for (name, v) in fields {
                    match (name.as_str(), v) {
                        ("ConnectionTimeout", Arg::Null) => {}
                        ("ConnectionTimeout", Arg::Number(n)) if *n == 0.0 => {}
                        ("ConnectionTimeout", Arg::Number(n)) if *n >= 1.0 && *n <= 86_400.0 => {
                            settings.connect_timeout = Duration::from_secs_f64(*n);
                        }
                        ("ConnectionTimeout", Arg::Number(_)) => {
                            return Err(unsupported(format!(
                                "{f}: ConnectionTimeout must be 0 or between 1 and 86400 seconds"
                            )));
                        }
                        ("ConnectionTimeout", v) => {
                            settings.connect_timeout = bicraft_data::wire::duration(f, name, v)?;
                        }
                        (n, _) => {
                            return Err(unsupported(format!(
                                "{f}: option `{n}` is not supported by bicraft (it takes ConnectionTimeout)"
                            )));
                        }
                    }
                }
            }
            Some(_) => return Err(unsupported(format!("{f}: the options must be a record"))),
        }
        self.fabric_source(kind, false, Some((workspace, database)), settings)
    }

    fn fabric_source(
        &self,
        kind: ItemKind,
        hierarchical: bool,
        pinned: Option<(String, String)>,
        settings: Settings,
    ) -> Result<Box<dyn Source>, ConnectError> {
        Ok(Box::new(FabricSource {
            kind,
            hierarchical,
            pinned,
            client: Client::new(
                &FABRIC,
                &settings.fabric_api,
                &settings,
                Arc::clone(&self.credentials),
            )?
            .with_told(self.told.clone()),
            settings,
            credentials: Arc::clone(&self.credentials),
            tls: self.tls()?,
            pool: self.pool.clone(),
            told: self.told.clone(),
            workspaces: None,
            items: HashMap::new(),
            inner: HashMap::new(),
        }))
    }
}

/// The navigation tree of one `Fabric.Warehouse`, `Lakehouse.Contents` or `FabricSql.Contents`
/// call: workspaces, their items, then each item's database as `Sql.Database` navigates it; of
/// one `OneLake.SqlAnalytics` call, the one item's database alone.
struct FabricSource {
    kind: ItemKind,
    hierarchical: bool,
    /// `OneLake.SqlAnalytics`' item: (workspace id, item name); paths start inside its database.
    pinned: Option<(String, String)>,
    client: Client,
    settings: Settings,
    credentials: CredentialProvider,
    tls: Arc<ClientConfig>,
    pool: Pool,
    told: Option<Told>,
    workspaces: Option<Vec<Workspace>>,
    /// Items by workspace id.
    items: HashMap<String, Vec<Item>>,
    /// The database of each item reached, by (workspace name, item name).
    inner: HashMap<(String, String), SqlSource>,
}

/// The one entry named `name`; two with that name are ambiguous.
fn by_name<'a, T>(
    list: &'a [T],
    name: &str,
    of: impl Fn(&T) -> &str,
    what: &str,
) -> Result<&'a T, ConnectError> {
    let mut found = list.iter().filter(|x| of(x) == name);
    match (found.next(), found.next()) {
        (Some(x), None) => Ok(x),
        (None, _) => Err(ConnectError::new(
            ConnectErrorKind::DataSource,
            format!("{PRODUCT}: no {what} `{name}`"),
        )),
        (Some(_), Some(_)) => Err(ConnectError::new(
            ConnectErrorKind::DataSource,
            format!("{PRODUCT}: two {what}s are named `{name}`: navigate by id instead"),
        )),
    }
}

impl FabricSource {
    fn workspaces(&mut self) -> Result<Vec<Workspace>, ConnectError> {
        if let Some(w) = &self.workspaces {
            return Ok(w.clone());
        }
        let list: Vec<Workspace> = self
            .client
            .list("/workspaces")?
            .iter()
            .filter_map(workspace)
            .collect();
        self.workspaces = Some(list.clone());
        Ok(list)
    }

    fn items(&mut self, ws: &Workspace) -> Result<Vec<Item>, ConnectError> {
        if let Some(i) = self.items.get(&ws.id) {
            return Ok(i.clone());
        }
        let path = format!("/workspaces/{}/{}", ws.id, self.kind.collection());
        let kind = self.kind;
        let list: Vec<Item> = self
            .client
            .list(&path)?
            .iter()
            .filter_map(|v| item(kind, v))
            .collect();
        self.items.insert(ws.id.clone(), list.clone());
        Ok(list)
    }

    /// The database of the item at `ws`/`it` (`ws` a workspace id when the item is pinned, else
    /// its name), opened at first use.
    fn inner(&mut self, ws: &str, it: &str) -> Result<&mut SqlSource, ConnectError> {
        let key = (ws.to_string(), it.to_string());
        if !self.inner.contains_key(&key) {
            let workspaces = self.workspaces()?;
            let w = if self.pinned.is_some() {
                workspaces
                    .iter()
                    .find(|w| w.id.eq_ignore_ascii_case(ws))
                    .ok_or_else(|| {
                        ConnectError::new(
                            ConnectErrorKind::DataSource,
                            format!("{PRODUCT}: no workspace with id `{ws}`"),
                        )
                    })?
                    .clone()
            } else {
                by_name(&workspaces, ws, |w| w.name.as_str(), "workspace")?.clone()
            };
            let items = self.items(&w)?;
            let i = by_name(&items, it, |i| i.name.as_str(), self.kind.noun())?.clone();
            if let Some(s) = i.status.as_deref().filter(|s| *s != "Success") {
                return Err(ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("{PRODUCT}: the SQL analytics endpoint of `{it}` is not ready ({s})"),
                ));
            }
            let (Some(endpoint), Some(database)) = (i.endpoint.clone(), i.database.clone()) else {
                return Err(ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("{PRODUCT}: `{it}` has no SQL connection string or database name"),
                ));
            };
            let srv = server::parse(&endpoint).map_err(|e| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("{PRODUCT}: the SQL connection string of `{it}` is not a host ({e})"),
                )
            })?;
            if srv.instance.is_some() || !self.client.endpoint_allowed(&srv.host) {
                return Err(ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!(
                        "{PRODUCT}: the SQL endpoint of `{it}` is not under {DOMAIN}; bicraft sends \
                         no token there"
                    ),
                ));
            }
            // Fabric's SQL endpoints take Microsoft Entra tokens only (Learn): a login never leaves
            let source = entra_source(
                EntraEndpoint {
                    server: srv,
                    text: endpoint,
                    database: Some(database),
                    hierarchical: self.hierarchical,
                },
                &self.settings,
                &self.credentials,
                (&self.tls, &self.pool, &self.told),
                (FABRIC.product, FABRIC.domain.to_string()),
            );
            self.inner.insert(key.clone(), source);
        }
        self.inner
            .get_mut(&key)
            .ok_or_else(|| net(format!("{PRODUCT}: no connection")))
    }

    /// How many path steps name the item: none when it is pinned, else the workspace and the item.
    fn depth(&self) -> usize {
        if self.pinned.is_some() { 0 } else { 2 }
    }

    /// The item a table path is in and the path inside its database.
    fn split<'p>(&mut self, path: &'p [String]) -> Result<(&mut SqlSource, &'p [String]), ConnectError> {
        if let Some((ws, it)) = self.pinned.clone() {
            return Ok((self.inner(&ws, &it)?, path));
        }
        match path {
            [ws, it, rest @ ..] => Ok((self.inner(ws, it)?, rest)),
            _ => Err(unsupported(format!(
                "{}: name a workspace and a {} first",
                self.kind.function(),
                self.kind.noun()
            ))),
        }
    }

    /// `q` with its paths inside the item of its table.
    fn local(&mut self, q: &RemoteQuery) -> Result<(&mut SqlSource, RemoteQuery), ConnectError> {
        let depth = self.depth();
        let prefix = q.table.get(..depth).map(<[String]>::to_vec).unwrap_or_default();
        let mut local = q.clone();
        local.table = q.table.get(depth..).map(<[String]>::to_vec).unwrap_or_default();
        for j in &mut local.joins {
            match j.table.strip_prefix(prefix.as_slice()) {
                Some(rest) => j.table = rest.to_vec(),
                None => {
                    return Err(unsupported(format!(
                        "{PRODUCT}: a join across items is not folded"
                    )));
                }
            }
        }
        let (source, _) = self.split(&q.table)?;
        Ok((source, local))
    }
}

impl Source for FabricSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        if path.len() < self.depth() {
            return Ok(None);
        }
        let (s, rest) = self.split(path)?;
        s.lookup(rest, name, kind)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        if self.pinned.is_some() {
            let (s, rest) = self.split(path)?;
            return s.list(rest);
        }
        match path {
            [] => Ok(self
                .workspaces()?
                .into_iter()
                .map(|w| NavEntry {
                    name: w.name,
                    kind: "Workspace".into(),
                    leaf: false,
                    fields: vec![("workspaceId".into(), w.id)],
                })
                .collect()),
            [ws] => {
                let workspaces = self.workspaces()?;
                let w = by_name(&workspaces, ws, |w| w.name.as_str(), "workspace")?.clone();
                let kind = self.kind;
                Ok(self
                    .items(&w)?
                    .into_iter()
                    .map(|i| NavEntry {
                        name: i.name,
                        kind: kind.kind().into(),
                        leaf: false,
                        fields: vec![(kind.id_field().into(), i.id)],
                    })
                    .collect())
            }
            _ => {
                let (s, rest) = self.split(path)?;
                s.list(rest)
            }
        }
    }

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        let inside = path.get(self.depth()..);
        match (path, inside, self.hierarchical) {
            (_, Some([]), false) | (_, Some([_]), true) => &["Schema", "Item"],
            ([], None, _) => &["workspaceId"],
            ([_], None, _) => self.kind.id_fields(),
            _ => &[],
        }
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let (s, rest) = self.split(path)?;
        s.columns(rest)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let (s, local) = self.local(q)?;
        s.fetch(&local, max_rows)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let (s, local) = self.local(q)?;
        s.native(&local)
    }

    fn folds_sort(&self) -> bool {
        true
    }

    fn folds_group(&self) -> bool {
        true
    }

    fn folds_products(&self) -> bool {
        true
    }

    fn folds_text_order(&self) -> bool {
        true
    }

    /// The foreign keys inside each item the tables are in, their paths under that item.
    fn foreign_keys(&mut self, tables: &[Vec<String>]) -> Result<Option<Vec<ForeignKey>>, ConnectError> {
        let mut items: Vec<Vec<String>> = Vec::new();
        let depth = self.depth();
        for t in tables {
            if let Some(p) = t.get(..depth)
                && !items.iter().any(|i| i.as_slice() == p)
            {
                items.push(p.to_vec());
            }
        }
        let mut out = Vec::new();
        for prefix in items {
            let local: Vec<Vec<String>> = tables
                .iter()
                .filter_map(|t| t.strip_prefix(prefix.as_slice()).map(<[String]>::to_vec))
                .collect();
            let (s, _) = self.split(&prefix)?;
            let full = |p: Vec<String>| prefix.iter().cloned().chain(p).collect::<Vec<String>>();
            for k in s.foreign_keys(&local)?.unwrap_or_default() {
                out.push(ForeignKey {
                    table: full(k.table),
                    columns: k.columns,
                    to_table: full(k.to_table),
                    to_columns: k.to_columns,
                });
            }
        }
        Ok(Some(out))
    }

    /// An item's node runs the query in its database.
    fn native_query(
        &mut self,
        path: &[String],
        native: &NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        if path.len() == self.depth() {
            let (s, rest) = self.split(path)?;
            return s.native_query(rest, native);
        }
        Err(unsupported(format!(
            "Value.NativeQuery: give a {} of {}",
            self.kind.noun(),
            self.kind.function()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_are_read_defensively() {
        let p = page(br#"{"value":[{"id":"a-1","displayName":"Sales"}],"continuationToken":"x y"}"#).unwrap();
        assert_eq!(p.continuation.as_deref(), Some("x y"));
        assert!(
            page(br#"{"value":[],"continuationToken":null}"#)
                .unwrap()
                .continuation
                .is_none()
        );
        assert!(page(b"[]").is_err() && page(br#"{"value":[],"continuationToken":5}"#).is_err());
        // an id that could leave its path segment is dropped
        assert!(workspace(&json!({"id": "../x", "displayName": "W"})).is_none());
        assert!(workspace(&json!({"id": "a", "displayName": " "})).is_none());
        let lake = json!({"id": "l1", "displayName": "Lake", "properties": {"sqlEndpointProperties": {
            "connectionString": "abc.datawarehouse.fabric.microsoft.com", "provisioningStatus": "InProgress"}}});
        let i = item(ItemKind::Lakehouse, &lake).unwrap();
        assert_eq!(i.status.as_deref(), Some("InProgress"));
        assert!(item(ItemKind::Warehouse, &lake).unwrap().endpoint.is_none());
        let e = api_error(
            401,
            br#"{"errorCode":"TokenExpired","message":"Access token has expired"}"#,
        );
        assert_eq!(e.kind, ConnectErrorKind::Credentials);
        assert!(e.message.contains("TokenExpired: Access token has expired"));
        assert_eq!(api_error(500, b"<html>").kind, ConnectErrorKind::DataSource);
        assert_eq!(bicraft_env::encode::url_part("a b/c"), "a%20b%2Fc");
    }

    #[test]
    fn endpoints_must_be_fabric_hosts() {
        let creds: CredentialProvider = Arc::new(|_| Err("none".into()));
        let real = Client::new(&FABRIC, API, &Settings::default(), Arc::clone(&creds)).unwrap();
        assert!(real.endpoint_allowed("x1.datawarehouse.fabric.microsoft.com"));
        assert!(real.endpoint_allowed("X1.DataWarehouse.Fabric.Microsoft.Com."));
        for bad in [
            "fabric.microsoft.com",
            "evilfabric.microsoft.com",
            "x.fabric.microsoft.com.evil.io",
            "127.0.0.1",
        ] {
            assert!(!real.endpoint_allowed(bad), "{bad}");
        }
        let test = Settings {
            fabric_api: "http://127.0.0.1:9/v1".into(),
            ..Settings::default()
        };
        assert!(
            Client::new(&FABRIC, &test.fabric_api, &test, Arc::clone(&creds))
                .unwrap()
                .endpoint_allowed("127.0.0.1")
        );
        // plain http only to a loopback test server
        let plain = Settings {
            fabric_api: "http://api.fabric.microsoft.com/v1".into(),
            ..Settings::default()
        };
        assert!(Client::new(&FABRIC, &plain.fabric_api, &plain, creds).is_err());
    }
}
