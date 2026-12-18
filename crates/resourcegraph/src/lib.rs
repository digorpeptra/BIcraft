//! L3: the Azure Resource Graph connector of bicraft's Power Query evaluator (Power BI
//! Desktop's Azure Resource Graph connector, `AzureResourceGraph.Query`).
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["resourcegraph"]`), it runs
//! `AzureResourceGraph.Query(query [, scope, subscription, managementGroup, options])` as
//! Microsoft Learn's connector page documents it, over Resource Graph's REST API
//! (`POST <Azure Resource Manager>/providers/Microsoft.ResourceGraph/resources`, [`client`]):
//!
//! - `scope` `"Tenant"` (the default without subscriptions or management groups),
//!   `"Subscription"` (the comma-separated `subscription` ids) or `"Management group"` (the
//!   comma-separated `managementGroup` ids) ([`Scope`]);
//! - the options record's `resultTruncated` (logical, default true): true returns the first
//!   1000 records, as the connector page says; false follows `$skipToken` to the last page, and
//!   a result the service cannot page is an error rather than a silent cut ([`call`]);
//! - the answer asked in Resource Graph's table format, so the columns, their order and their
//!   types come from the service ([`answer`]): `string` text, `integer` whole numbers, `number`
//!   floating point, `boolean` logical, `datetime` a date-time on UTC's clock, `object` (and any
//!   other type) records, lists or scalars as the JSON holds them.
//!
//! Requests carry a Microsoft Entra access token for Azure Resource Manager that the caller
//! provides ([`TokenProvider`]; this crate never signs in by itself). Every exchange is bounded
//! in time, bytes, pages and rows; a throttled answer (HTTP 429) is retried after the time the
//! service names when that wait is short, else it is an error naming it. No real tenant has been
//! reached yet: the REST API is implemented from Microsoft Learn and tested against the fake
//! server of [`fake`]. See `docs/formats/resource-graph.md`.
//!
//! The same client, bounds and token run Azure Cost Management's `AzureCostManagement.Tables`
//! ([`cost`], connector `costmanagement`), over the Microsoft.Consumption REST API. See
//! `docs/formats/cost-management.md`.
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
mod call;
mod client;
pub mod cost;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{Arg, ConnectError, ConnectErrorKind, Connector, Source};
use serde_json::{Map, Value, json};

pub use answer::{read_error, read_page};

/// The environment variables the engine's default token provider and [`Settings::from_env`]
/// read.
pub const TOKEN_ENV: &str = "BICRAFT_RESOURCE_GRAPH_TOKEN";
pub const ENDPOINT_ENV: &str = "BICRAFT_RESOURCE_GRAPH_ENDPOINT";
pub const CA_FILE_ENV: &str = "BICRAFT_RESOURCE_GRAPH_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_RESOURCE_GRAPH_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_RESOURCE_GRAPH_ENCRYPT";

/// The M function this connector runs.
pub const FUNCTION: &str = "AzureResourceGraph.Query";
pub const FUNCTIONS: [&str; 1] = [FUNCTION];

/// The one data source of the connector (its calls name no server): credentials, sign-ins and
/// privacy levels key it by this name.
pub const SOURCE: &str = "AzureResourceGraph";

/// Azure Resource Manager in Azure's public cloud, where requests go by default.
pub const DEFAULT_ENDPOINT: &str = "https://management.azure.com";

/// The REST API version every request names (Learn's *Resources - Resources* page).
pub const API_VERSION: &str = "2024-04-01";

/// Records per page (`$top`), Resource Graph's largest page and the connector page's 1000
/// records of a truncated result.
pub const PAGE_ROWS: usize = 1000;

/// Longest token accepted, in bytes.
const MAX_TOKEN: usize = 16 * 1024;
/// Longest query accepted, in bytes.
const MAX_QUERY: usize = 256 * 1024;
/// Most subscription or management group ids of one call.
const MAX_IDS: usize = 1000;
/// Longest id.
const MAX_ID: usize = 256;

/// A Microsoft Entra access token. Its `Debug` output hides it; it has no `Display`.
#[derive(Clone)]
pub struct Token(Arc<str>);

impl Token {
    /// A token as typed: trimmed, 1 to 16 KiB of visible ASCII (it travels in an HTTP header).
    pub fn new(text: &str) -> Result<Self, String> {
        let t = text.trim();
        if t.is_empty() || t.len() > MAX_TOKEN || !t.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(format!(
                "an Azure Resource Graph access token is 1 to {MAX_TOKEN} visible ASCII characters"
            ));
        }
        Ok(Self(t.into()))
    }

    /// The token itself, for a connector that sends it to Azure Resource Manager on its own (the
    /// Azure Synapse Analytics workspace listings); never shown.
    pub fn text(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(***)")
    }
}

/// Where the token comes from, asked when the first request runs (`Err`: why there is none,
/// shown to the user).
pub type TokenProvider = Arc<dyn Fn() -> Result<Token, String> + Send + Sync>;

/// How the connector connects.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Azure Resource Manager's URL (`https://management.azure.com`, or a national cloud's).
    pub endpoint: String,
    pub connect_timeout: Duration,
    /// Longest time one request may take, its whole answer read.
    pub request_timeout: Duration,
    /// HTTPS only (the default); false also accepts an `http://` endpoint (tests).
    pub encrypt: bool,
    /// Accept any server certificate (still encrypted, but not authenticated).
    pub trust_server_certificate: bool,
    /// Trusted CA certificates (DER) in place of the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest answer of one page (bytes).
    pub max_page_bytes: u64,
    /// Most pages of one query.
    pub max_pages: usize,
    /// Longest wait before retrying a throttled request; a longer one is an error.
    pub max_throttle_wait: Duration,
    /// Most retries of throttled requests in one query.
    pub max_retries: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            endpoint: DEFAULT_ENDPOINT.to_string(),
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(5 * 60),
            encrypt: true,
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            max_page_bytes: 64 << 20,
            max_pages: 10_000,
            max_throttle_wait: Duration::from_secs(10),
            max_retries: 5,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_RESOURCE_GRAPH_ENDPOINT` (Azure Resource Manager's URL),
    /// `BICRAFT_RESOURCE_GRAPH_CA_FILE` (a PEM file of CA certificates),
    /// `BICRAFT_RESOURCE_GRAPH_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and
    /// `BICRAFT_RESOURCE_GRAPH_ENCRYPT` (`0`/`false`: plain HTTP allowed) applied.
    pub fn from_env() -> Result<Self, String> {
        let mut s = Self::default();
        if let Ok(v) = bicraft_env::var(ENDPOINT_ENV)
            && !v.trim().is_empty()
        {
            endpoint(&v).map_err(|e| format!("{ENDPOINT_ENV}: {e}"))?;
            s.endpoint = v.trim().to_string();
        }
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

/// Azure Resource Manager's endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// `https` (else `http`).
    pub tls: bool,
    /// The host in lower case (an IPv6 address without brackets).
    pub host: String,
    pub port: u16,
}

impl Endpoint {
    /// `scheme://host[:port]`, what request paths follow.
    pub fn base(&self) -> String {
        let (scheme, default) = if self.tls { ("https", 443) } else { ("http", 80) };
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == default {
            format!("{scheme}://{host}")
        } else {
            format!("{scheme}://{host}:{}", self.port)
        }
    }
}

/// Reads an endpoint: `https://<host>[:port][/]` (`http://` too, checked against the settings by
/// the connector). No path, query string or user info.
pub fn endpoint(text: &str) -> Result<Endpoint, String> {
    let bad = || {
        format!(
            "`{}` is not Azure Resource Manager's URL (https://management.azure.com)",
            text.trim().chars().take(80).collect::<String>()
        )
    };
    let lower = text.trim().to_ascii_lowercase();
    let (tls, rest) = if let Some(r) = lower.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = lower.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(bad());
    };
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.is_empty() || authority.contains(['/', '?', '#', '@', '\\', ' ']) {
        return Err(bad());
    }
    let (host, port) =
        bicraft_data::wire::host_port(authority, "Azure Resource Graph", if tls { 443 } else { 80 })?;
    if host.is_empty() {
        return Err(bad());
    }
    Ok(Endpoint {
        tls,
        host: host.to_ascii_lowercase(),
        port,
    })
}

/// The scope of the access token a sign-in asks for: Azure Resource Manager's own URL
/// (`https://management.azure.com/.default` by default).
pub fn token_scope(endpoint_text: &str) -> Result<String, String> {
    Ok(format!("{}/.default", endpoint(endpoint_text)?.base()))
}

/// What a query runs over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// Every subscription the signed-in account can read (Resource Graph's default).
    Tenant,
    /// These subscriptions.
    Subscriptions(Vec<String>),
    /// These management groups.
    ManagementGroups(Vec<String>),
}

/// One call's query, scope and truncation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub query: String,
    pub scope: Scope,
    /// `resultTruncated` (default true): the first [`PAGE_ROWS`] records only.
    pub truncated: bool,
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// The ids of a comma-separated list (the connector page's `"subscription 1, subscription 2"`),
/// trimmed, empty ones dropped: at most 1000, each 1 to 256 characters without control
/// characters.
pub fn ids(text: &str) -> Result<Vec<String>, String> {
    let out: Vec<String> = text
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();
    if out.len() > MAX_IDS {
        return Err(format!("at most {MAX_IDS} ids"));
    }
    if out
        .iter()
        .any(|i| i.chars().count() > MAX_ID || i.chars().any(char::is_control))
    {
        return Err(format!(
            "an id is 1 to {MAX_ID} characters without control characters"
        ));
    }
    Ok(out)
}

/// The scope argument: `Tenant`, `Subscription` or `Management group` (case and spaces
/// ignored).
pub fn scope_name(text: &str) -> Option<&'static str> {
    let t: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    match t.as_str() {
        "tenant" => Some("Tenant"),
        "subscription" => Some("Subscription"),
        "managementgroup" => Some("Management group"),
        _ => None,
    }
}

/// The arguments of a call: `query`, then optionally `scope`, `subscription`,
/// `managementGroup` and the options record (`resultTruncated` only).
pub fn arguments(args: &[Arg]) -> Result<Query, ConnectError> {
    const F: &str = FUNCTION;
    if args.is_empty() || args.len() > 5 {
        return Err(unsupported(format!(
            "{F} takes a query, then optionally a scope, subscription ids, management group ids and an options record"
        )));
    }
    let query = match args.first() {
        Some(Arg::Text(t)) if !t.trim().is_empty() && t.len() <= MAX_QUERY => t.clone(),
        Some(Arg::Text(_)) => {
            return Err(unsupported(format!(
                "{F}: the query must be 1 to {MAX_QUERY} bytes of text"
            )));
        }
        _ => return Err(unsupported(format!("{F}: the query must be text"))),
    };
    let text = |i: usize, what: &str| -> Result<Option<&str>, ConnectError> {
        match args.get(i) {
            None | Some(Arg::Null) => Ok(None),
            Some(Arg::Text(t)) if t.trim().is_empty() => Ok(None),
            Some(Arg::Text(t)) => Ok(Some(t.as_str())),
            Some(_) => Err(unsupported(format!("{F}: the {what} must be text"))),
        }
    };
    let scope = text(1, "scope")?;
    let list = |i: usize, what: &str| -> Result<Vec<String>, ConnectError> {
        match text(i, what)? {
            Some(t) => ids(t).map_err(|m| unsupported(format!("{F}: the {what}: {m}"))),
            None => Ok(Vec::new()),
        }
    };
    let subscriptions = list(2, "subscription ids")?;
    let groups = list(3, "management group ids")?;
    let scope = match (
        scope.map(|s| (s, scope_name(s))),
        subscriptions.is_empty(),
        groups.is_empty(),
    ) {
        (Some((s, None)), ..) => {
            return Err(unsupported(format!(
                "{F}: the scope `{}` is not Tenant, Subscription or Management group",
                s.chars().take(80).collect::<String>()
            )));
        }
        (Some((_, Some("Tenant"))) | None, true, true) => Scope::Tenant,
        (Some((_, Some("Tenant"))), ..) => {
            return Err(unsupported(format!(
                "{F}: the Tenant scope names no subscription or management group (choose the Subscription or \
                 Management group scope)"
            )));
        }
        (Some((_, Some("Subscription"))) | None, false, true) => Scope::Subscriptions(subscriptions),
        (Some((_, Some("Management group"))) | None, true, false) => Scope::ManagementGroups(groups),
        (Some((_, Some("Subscription"))), true, _) => {
            return Err(unsupported(format!(
                "{F}: the Subscription scope needs subscription ids (the third argument)"
            )));
        }
        (Some((_, Some("Management group"))), _, true) => {
            return Err(unsupported(format!(
                "{F}: the Management group scope needs management group ids (the fourth argument)"
            )));
        }
        _ => {
            return Err(unsupported(format!(
                "{F}: a query runs over subscriptions or management groups, not both: keep the ids of its scope only"
            )));
        }
    };
    let mut truncated = true;
    match args.get(4) {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            for (name, v) in fields {
                match (name.as_str(), v) {
                    (_, Arg::Null) => {}
                    ("resultTruncated", Arg::Logical(b)) => truncated = *b,
                    ("resultTruncated", _) => {
                        return Err(unsupported(format!(
                            "{F}: the option resultTruncated must be true or false"
                        )));
                    }
                    (other, _) => {
                        return Err(unsupported(format!(
                            "{F}: the option `{}` is not supported by bicraft (the connector page documents \
                             resultTruncated only)",
                            other.chars().take(80).collect::<String>()
                        )));
                    }
                }
            }
        }
        Some(_) => return Err(unsupported(format!("{F}: the options must be a record"))),
    }
    Ok(Query {
        query,
        scope,
        truncated,
    })
}

/// The JSON body of one request (Learn, *Resources - Resources*: `QueryRequest`): the query,
/// the scope's ids, and options asking for a page of [`PAGE_ROWS`] records in the table format,
/// from `skip_token` when given.
pub fn request_body(q: &Query, skip_token: Option<&str>) -> Vec<u8> {
    let mut options = Map::new();
    options.insert("$top".into(), json!(PAGE_ROWS));
    options.insert("resultFormat".into(), json!("table"));
    if let Some(t) = skip_token {
        options.insert("$skipToken".into(), json!(t));
    }
    let mut body = Map::new();
    body.insert("query".into(), json!(q.query));
    match &q.scope {
        Scope::Tenant => {}
        Scope::Subscriptions(s) => {
            body.insert("subscriptions".into(), json!(s));
        }
        Scope::ManagementGroups(g) => {
            body.insert("managementGroups".into(), json!(g));
        }
    }
    body.insert("options".into(), Value::Object(options));
    Value::Object(body).to_string().into_bytes()
}

/// The connector.
pub struct ResourceGraphConnector {
    token: TokenProvider,
    settings: Settings,
}

impl ResourceGraphConnector {
    pub fn new(token: TokenProvider, settings: Settings) -> Self {
        Self { token, settings }
    }
}

impl Connector for ResourceGraphConnector {
    fn name(&self) -> &'static str {
        "resourcegraph"
    }

    fn handles(&self, function: &str) -> bool {
        FUNCTIONS.contains(&function)
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if !self.handles(function) {
            return Err(unsupported(format!(
                "`{function}` is not an Azure Resource Graph function"
            )));
        }
        let q = arguments(args)?;
        let e = endpoint(&self.settings.endpoint).map_err(|m| unsupported(format!("{function}: {m}")))?;
        if !e.tls && self.settings.encrypt {
            return Err(unsupported(format!(
                "{function}: `{}` is plain HTTP; Azure Resource Manager is reached over HTTPS (set {ENCRYPT_ENV}=0 \
                 for a local test server)",
                e.base()
            )));
        }
        Ok(Box::new(call::Call::new(
            client::Client::new(&e, &self.settings),
            Arc::clone(&self.token),
            &self.settings,
            q,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Arg {
        Arg::Text(s.into())
    }

    #[test]
    fn endpoints_and_scopes() {
        let e = endpoint("https://Management.Azure.com/").unwrap();
        assert_eq!(e.base(), "https://management.azure.com");
        assert_eq!(
            token_scope(DEFAULT_ENDPOINT).unwrap(),
            "https://management.azure.com/.default"
        );
        assert_eq!(
            endpoint("http://127.0.0.1:8080").unwrap().base(),
            "http://127.0.0.1:8080"
        );
        for bad in [
            "",
            "management.azure.com",
            "https://management.azure.com/providers",
            "https://u@management.azure.com",
            "ftp://management.azure.com",
        ] {
            assert!(endpoint(bad).is_err(), "{bad}");
        }
        let tok = Token::new("hunter2").unwrap();
        assert!(!format!("{tok:?}").contains("hunter2"));
        assert!(Token::new("a b").is_err());
    }

    #[test]
    fn checked_arguments() {
        let q = t("Resources | project id");
        let tenant = arguments(std::slice::from_ref(&q)).unwrap();
        assert_eq!((tenant.scope, tenant.truncated), (Scope::Tenant, true));
        let subs = arguments(&[q.clone(), t("subscription"), t(" a , b,, "), Arg::Null]).unwrap();
        assert_eq!(subs.scope, Scope::Subscriptions(vec!["a".into(), "b".into()]));
        let mgs = arguments(&[
            q.clone(),
            Arg::Null,
            t(""),
            t("mg1"),
            Arg::Record(vec![("resultTruncated".into(), Arg::Logical(false))]),
        ])
        .unwrap();
        assert_eq!(mgs.scope, Scope::ManagementGroups(vec!["mg1".into()]));
        assert!(!mgs.truncated);
        for bad in [
            vec![],
            vec![t(" ")],
            vec![Arg::Number(1.0)],
            vec![q.clone(), t("Resource group")],
            vec![q.clone(), t("Tenant"), t("a")],
            vec![q.clone(), t("Subscription")],
            vec![q.clone(), t("Management group"), Arg::Null, Arg::Null],
            vec![q.clone(), Arg::Null, t("a"), t("mg")],
            vec![q.clone(), Arg::Null, Arg::Null, Arg::Null, Arg::Number(1.0)],
            vec![
                q.clone(),
                Arg::Null,
                Arg::Null,
                Arg::Null,
                Arg::Record(vec![("$top".into(), Arg::Number(5.0))]),
            ],
            vec![
                q.clone(),
                Arg::Null,
                Arg::Null,
                Arg::Null,
                Arg::Record(vec![("resultTruncated".into(), t("no"))]),
            ],
            vec![q.clone(), Arg::Null, Arg::Null, Arg::Null, Arg::Null, Arg::Null],
        ] {
            assert!(arguments(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn bodies_name_the_scope_and_the_page() {
        let q = Query {
            query: "Resources".into(),
            scope: Scope::ManagementGroups(vec!["mg".into()]),
            truncated: false,
        };
        let b: Value = serde_json::from_slice(&request_body(&q, Some("tok"))).unwrap();
        assert_eq!(b["managementGroups"], json!(["mg"]));
        assert!(b.get("subscriptions").is_none());
        assert_eq!(b["options"]["$skipToken"], "tok");
        assert_eq!(b["options"]["resultFormat"], "table");
    }
}
