//! L3: the Azure Cosmos DB connector of bicraft's Power Query evaluator (Power BI Desktop's
//! Azure Cosmos DB v1 connector, `DocumentDB.Contents`, and its v2 connector,
//! `CosmosDB.Contents`).
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["cosmosdb"]`), it runs
//! `DocumentDB.Contents(url [, database, collection, options])` over the REST API of Cosmos DB's
//! SQL (Core) API ([`client`]):
//!
//! - with the account's endpoint alone (`https://<account>.documents.azure.com:443/`): its
//!   databases (`id`, `Collections`), each `Collections` the database's collections (`db_id`,
//!   `id`, `Documents`), each `Documents` the collection's documents, one `Document` record per
//!   document ([`tables`]); nested tables are read when used;
//! - with a database: that database's collections; with a database and a collection: that
//!   collection's documents;
//! - `CosmosDB.Contents(host [, options])` (the v2 connector, [`v2`]): a navigation table of the
//!   databases, then their containers, each container a table whose columns are read from its
//!   first 1,000 documents; the options record's `NUMBER_OF_RETRIES` bounds the retries of
//!   HTTP 408, 412 and 429 answers, and its two passdown options are accepted (bicraft sends no
//!   aggregate or sort to the service).
//!
//! Microsoft Learn documents the connector's Navigator (databases, then a collection whose
//! documents are records) but no longer publishes `DocumentDB.Contents`' reference page: the
//! column names above are bicraft's own, not compared with Power BI Desktop, and the options
//! record is refused unless empty. Requests carry the master-key authorization token made from
//! the account key ([`sign`]); the caller provides the key ([`CredentialProvider`]). Every
//! exchange is bounded in time, bytes, pages and rows. No real account has been reached yet:
//! the REST API is implemented from Microsoft Learn and tested against the fake server of
//! [`fake`]. See `docs/formats/cosmosdb.md`.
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
pub mod sign;
mod tables;
pub mod v2;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use bicraft_data::connect::{Arg, ConnectError, ConnectErrorKind, Connector, Source};

pub use answer::{read_error, read_ids, read_page};

/// The environment variables the engine's default credential and [`Settings::from_env`] read.
pub const KEY_ENV: &str = "BICRAFT_COSMOSDB_KEY";
pub const CA_FILE_ENV: &str = "BICRAFT_COSMOSDB_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_COSMOSDB_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_COSMOSDB_ENCRYPT";

/// The M functions this connector runs.
pub const FUNCTIONS: [&str; 2] = ["DocumentDB.Contents", V2];

/// The v2 connector's function.
pub const V2: &str = "CosmosDB.Contents";

/// Most retries `NUMBER_OF_RETRIES` may ask for.
const MAX_RETRIES: u32 = 100;

/// The REST API version every request names (`x-ms-version`), the one of Learn's access-control
/// samples.
pub const API_VERSION: &str = "2018-12-31";

/// Largest account key accepted, decoded (Cosmos DB's keys are 64 bytes).
const MAX_KEY: usize = 1024;

/// An account key (a primary or secondary key, read-write or read-only), decoded from base64.
/// Its `Debug` output hides it; it has no `Display`.
#[derive(Clone)]
pub struct AccountKey(Arc<[u8]>);

impl AccountKey {
    /// A key as the portal shows it: base64, 1 to 1024 bytes decoded.
    pub fn new(text: &str) -> Result<Self, String> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(text.trim())
            .map_err(|_| "an Azure Cosmos DB account key is base64 text".to_string())?;
        if bytes.is_empty() || bytes.len() > MAX_KEY {
            return Err(format!("an Azure Cosmos DB account key is 1 to {MAX_KEY} bytes"));
        }
        Ok(Self(bytes.into()))
    }

    fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for AccountKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccountKey(***)")
    }
}

/// Where the key of an account comes from, asked with the account's [`key`] when the first
/// request runs (`Err`: why there is none, shown to the user).
pub type CredentialProvider = Arc<dyn Fn(&str) -> Result<AccountKey, String> + Send + Sync>;

/// How the connector connects.
#[derive(Debug, Clone)]
pub struct Settings {
    pub connect_timeout: Duration,
    /// Longest time one request may take, its whole answer read.
    pub request_timeout: Duration,
    /// HTTPS only (the default); false also accepts `http://` URLs (tests).
    pub encrypt: bool,
    /// Accept any server certificate (still encrypted, but not authenticated): the local
    /// emulator's self-signed certificate.
    pub trust_server_certificate: bool,
    /// Trusted CA certificates (DER) in place of the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest answer of one page (bytes).
    pub max_page_bytes: u64,
    /// Most pages of one listing or query.
    pub max_pages: usize,
    /// How a throttled request (HTTP 429) is retried.
    pub retry: bicraft_data::retry::Retry,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(10 * 60),
            encrypt: true,
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            max_page_bytes: 32 << 20,
            max_pages: 100_000,
            retry: bicraft_data::retry::Retry::default(),
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_COSMOSDB_CA_FILE` (a PEM file of CA certificates),
    /// `BICRAFT_COSMOSDB_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and `BICRAFT_COSMOSDB_ENCRYPT`
    /// (`0`/`false`: plain HTTP allowed) applied.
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

/// An account's endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// `https` (else `http`).
    pub tls: bool,
    /// The host in lower case (an IPv6 address without brackets).
    pub host: String,
    pub port: u16,
}

impl Endpoint {
    fn host_shown(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        }
    }

    /// `scheme://host[:port]`, what request paths follow.
    fn base(&self) -> String {
        let (scheme, default) = if self.tls { ("https", 443) } else { ("http", 80) };
        if self.port == default {
            format!("{scheme}://{}", self.host_shown())
        } else {
            format!("{scheme}://{}:{}", self.host_shown(), self.port)
        }
    }
}

fn bad_url(text: &str) -> String {
    format!(
        "`{}` is not an Azure Cosmos DB endpoint (the account's URI, https://<account>.documents.azure.com:443/)",
        text.trim().chars().take(80).collect::<String>()
    )
}

/// Reads an endpoint argument: `https://<host>[:port][/]` (`http://` too, checked against the
/// settings by the connector). No path, query string or user info.
pub fn endpoint(text: &str) -> Result<Endpoint, String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let (tls, rest) = if let Some(r) = lower.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = lower.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(bad_url(text));
    };
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.is_empty() || authority.contains(['/', '?', '#', '@', '\\', ' ']) {
        return Err(bad_url(text));
    }
    let (host, port) =
        bicraft_data::wire::host_port(authority, "Azure Cosmos DB", if tls { 443 } else { 80 })?;
    if host.is_empty() {
        return Err(bad_url(text));
    }
    Ok(Endpoint {
        tls,
        host: host.to_ascii_lowercase(),
        port,
    })
}

/// The name credentials and privacy levels key an account by: its host in lower case, with
/// `:port` when written and not 443 (`bicraft_data::privacy::normalize("cosmosdb", …)`).
pub fn key(text: &str) -> String {
    bicraft_data::privacy::normalize("cosmosdb", text)
}

/// `text` percent-encoded as one URL path segment (RFC 3986 unreserved characters kept).
pub fn encode_segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// A database or collection id as an argument names it: 1 to 255 characters, none of the
/// characters Cosmos DB refuses in an id (`/`, `\`, `?`, `#`).
fn id_arg(what: &str, v: Option<&Arg>) -> Result<Option<String>, ConnectError> {
    match v {
        None | Some(Arg::Null) => Ok(None),
        Some(Arg::Text(t)) if valid_id(t) => Ok(Some(t.clone())),
        Some(Arg::Text(_)) => Err(unsupported(format!(
            "DocumentDB.Contents: the {what} must be an id of 1 to 255 characters without /, \\, ? or #"
        ))),
        Some(_) => Err(unsupported(format!(
            "DocumentDB.Contents: the {what} must be text"
        ))),
    }
}

/// Whether `id` can name a database or collection (Learn: at most 255 characters, no `/`, `\`,
/// `?` or `#`).
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().count() <= 255 && !id.contains(['/', '\\', '?', '#'])
}

/// What one call lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Level {
    /// The account's databases.
    Databases,
    /// A database's collections.
    Collections(String),
    /// A collection's documents.
    Documents(String, String),
}

/// The arguments of a call: its endpoint text and what it lists. The options record is refused
/// unless empty or all null (Learn documents none).
pub fn arguments(args: &[Arg]) -> Result<(&str, Level), ConnectError> {
    const F: &str = "DocumentDB.Contents";
    if args.is_empty() || args.len() > 4 {
        return Err(unsupported(format!(
            "{F} takes an endpoint URL, then optionally a database, a collection and an options record"
        )));
    }
    let url = match args.first() {
        Some(Arg::Text(t)) => t.as_str(),
        _ => return Err(unsupported(format!("{F}: the endpoint URL must be text"))),
    };
    match args.get(3) {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            if let Some((name, _)) = fields.iter().find(|(_, v)| *v != Arg::Null) {
                return Err(unsupported(format!(
                    "{F}: the option `{}` is not supported by bicraft (Microsoft Learn documents no options for this \
                     function)",
                    name.chars().take(80).collect::<String>()
                )));
            }
        }
        Some(_) => return Err(unsupported(format!("{F}: the options must be a record"))),
    }
    let database = id_arg("database", args.get(1))?;
    let collection = id_arg("collection", args.get(2))?;
    let level = match (database, collection) {
        (None, None) => Level::Databases,
        (Some(d), None) => Level::Collections(d),
        (Some(d), Some(c)) => Level::Documents(d, c),
        (None, Some(_)) => {
            return Err(unsupported(format!(
                "{F}: a collection is named with its database (the second argument)"
            )));
        }
    };
    Ok((url, level))
}

/// The checked options of a `CosmosDB.Contents` call (Learn, *Azure Cosmos DB v2*).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct V2Options {
    /// `NUMBER_OF_RETRIES`: the retries of an answer HTTP 408, 412 or 429 (default 5).
    pub retries: Option<u32>,
    /// `ENABLE_AVERAGE_FUNCTION_PASSDOWN` (default 1): accepted; bicraft computes averages itself.
    pub average_passdown: Option<bool>,
    /// `ENABLE_SORT_PASSDOWN_FOR_MULTIPLE_COLUMNS` (default 0): accepted; bicraft sorts itself.
    pub sort_passdown: Option<bool>,
}

/// A whole number written as text (`"10"`, Learn's sample) or as a number.
fn whole(v: &Arg) -> Option<f64> {
    let n = match v {
        Arg::Number(n) => *n,
        Arg::Text(t) => t.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    (n.is_finite() && n.fract() == 0.0).then_some(n)
}

/// The arguments of a `CosmosDB.Contents` call: its endpoint text and options.
pub fn v2_arguments(args: &[Arg]) -> Result<(&str, V2Options), ConnectError> {
    if args.is_empty() || args.len() > 2 {
        return Err(unsupported(format!(
            "{V2} takes the account's endpoint, then optionally an options record"
        )));
    }
    let url = match args.first() {
        Some(Arg::Text(t)) => t.as_str(),
        _ => return Err(unsupported(format!("{V2}: the endpoint must be text"))),
    };
    let mut o = V2Options::default();
    let fields = match args.get(1) {
        None | Some(Arg::Null) => &[][..],
        Some(Arg::Record(f)) => f.as_slice(),
        Some(_) => return Err(unsupported(format!("{V2}: the options must be a record"))),
    };
    let flag = |name: &str, v: &Arg| match whole(v) {
        Some(0.0) => Ok(false),
        Some(1.0) => Ok(true),
        _ => Err(unsupported(format!("{V2}: {name} must be 0 or 1"))),
    };
    for (name, v) in fields {
        if *v == Arg::Null {
            continue;
        }
        match name.as_str() {
            "NUMBER_OF_RETRIES" => {
                o.retries = Some(
                    whole(v)
                        .filter(|n| (0.0..=f64::from(MAX_RETRIES)).contains(n))
                        .map(|n| n as u32)
                        .ok_or_else(|| {
                            unsupported(format!(
                                "{V2}: NUMBER_OF_RETRIES must be a whole number from 0 to {MAX_RETRIES}"
                            ))
                        })?,
                );
            }
            "ENABLE_AVERAGE_FUNCTION_PASSDOWN" => o.average_passdown = Some(flag(name, v)?),
            "ENABLE_SORT_PASSDOWN_FOR_MULTIPLE_COLUMNS" => o.sort_passdown = Some(flag(name, v)?),
            other => {
                return Err(unsupported(format!(
                    "{V2}: the option `{}` is not supported by bicraft (NUMBER_OF_RETRIES, \
                     ENABLE_AVERAGE_FUNCTION_PASSDOWN, ENABLE_SORT_PASSDOWN_FOR_MULTIPLE_COLUMNS)",
                    other.chars().take(80).collect::<String>()
                )));
            }
        }
    }
    Ok((url, o))
}

/// The connector.
pub struct CosmosDbConnector {
    credentials: CredentialProvider,
    settings: Settings,
}

impl CosmosDbConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
        }
    }
}

impl Connector for CosmosDbConnector {
    fn name(&self) -> &'static str {
        "cosmosdb"
    }

    fn handles(&self, function: &str) -> bool {
        FUNCTIONS.contains(&function)
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if !self.handles(function) {
            return Err(unsupported(format!(
                "`{function}` is not an Azure Cosmos DB function"
            )));
        }
        let (url, v2) = if function == V2 {
            let (url, o) = v2_arguments(args)?;
            (url, Some(o))
        } else {
            (arguments(args)?.0, None)
        };
        let e = endpoint(url).map_err(|m| unsupported(format!("{function}: {m}")))?;
        if !e.tls && self.settings.encrypt {
            return Err(unsupported(format!(
                "{function}: `{}` is plain HTTP; Azure Cosmos DB is reached over HTTPS (set {ENCRYPT_ENV}=0 for a \
                 local test server)",
                url.trim().chars().take(80).collect::<String>()
            )));
        }
        if let Some(o) = v2 {
            let mut settings = self.settings.clone();
            if let Some(n) = o.retries {
                settings.retry.max_retries = n;
            }
            let account =
                tables::Account::retrying(e, &settings, Arc::clone(&self.credentials), url, client::RETRY_V2);
            return Ok(Box::new(v2::Navigator::new(account)));
        }
        let (_, level) = arguments(args)?;
        let account = tables::Account::new(e, &self.settings, Arc::clone(&self.credentials), url);
        Ok(Box::new(tables::Call::new(account, level)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_and_keys() {
        let e = endpoint("https://Contoso.documents.azure.com:443/").unwrap();
        assert_eq!(e.host, "contoso.documents.azure.com");
        assert_eq!((e.port, e.tls), (443, true));
        assert_eq!(e.base(), "https://contoso.documents.azure.com");
        assert_eq!(
            key("https://Contoso.documents.azure.com:443/"),
            "contoso.documents.azure.com"
        );
        assert_eq!(key("https://localhost:8081/"), "localhost:8081");
        assert_eq!(key("http://[::1]:8081"), "[::1]:8081");
        for bad in [
            "",
            "contoso",
            "ftp://contoso.documents.azure.com",
            "https://contoso.documents.azure.com/dbs/x",
            "https://u@contoso.documents.azure.com",
            "https://contoso.documents.azure.com/?a=b",
            "https://",
        ] {
            assert!(endpoint(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn privacy_keys_are_the_credential_keys() {
        for url in [
            "https://Contoso.documents.azure.com:443/",
            "https://contoso.documents.azure.com",
            "http://127.0.0.1:8081/",
            "https://LOCALHOST:8081",
        ] {
            // levels are looked up by the normalized name again
            let k = key(url);
            assert_eq!(key(&k), k, "{url}");
        }
        assert_eq!(
            key("https://contoso.documents.azure.com/"),
            key("HTTPS://CONTOSO.documents.azure.com:443")
        );
    }

    #[test]
    fn secrets_hidden() {
        let k = AccountKey::new("aHVudGVyMg==").unwrap();
        assert!(!format!("{k:?}").contains("aHVudGVyMg"));
        assert!(AccountKey::new("not base64!").is_err());
    }

    #[test]
    fn checked_arguments() {
        let t = |s: &str| Arg::Text(s.into());
        let u = t("https://a.documents.azure.com:443/");
        assert_eq!(arguments(std::slice::from_ref(&u)).unwrap().1, Level::Databases);
        assert_eq!(
            arguments(&[u.clone(), t("db"), Arg::Null]).unwrap().1,
            Level::Collections("db".into())
        );
        assert_eq!(
            arguments(&[
                u.clone(),
                t("db"),
                t("c"),
                Arg::Record(vec![("X".into(), Arg::Null)])
            ])
            .unwrap()
            .1,
            Level::Documents("db".into(), "c".into())
        );
        for bad in [
            vec![],
            vec![Arg::Number(1.0)],
            vec![u.clone(), Arg::Null, t("c")],
            vec![u.clone(), t("a/b")],
            vec![
                u.clone(),
                t("db"),
                t("c"),
                Arg::Record(vec![("MaxItems".into(), Arg::Number(5.0))]),
            ],
            vec![u.clone(), t("db"), t("c"), Arg::Number(1.0)],
            vec![u.clone(), t("db"), t("c"), Arg::Null, Arg::Null],
        ] {
            assert!(arguments(&bad).is_err(), "{bad:?}");
        }
    }
}
