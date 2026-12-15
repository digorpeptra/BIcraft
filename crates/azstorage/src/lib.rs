//! L3: the Azure Blob Storage and Azure Data Lake Storage Gen2 connectors of bicraft's Power
//! Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["azurestorage"]`), it runs the M functions of Power Query's
//! Azure Blob Storage and Azure Data Lake Storage Gen2 connectors (Microsoft Learn, *Power Query
//! M function reference* and the connector pages) over the Storage REST API ([`client`]):
//!
//! - `AzureStorage.Blobs(account, options?)`: the account's containers (`Name`, `Data`), each
//!   `Data` the container's blobs with the columns of a folder's files (`Content`, `Name`,
//!   `Extension`, `Date accessed`, `Date modified`, `Date created`, `Attributes`, `Folder Path`),
//!   so `Csv.Document([Content])` and the other file functions read them; `Content` is read when
//!   used ([`files`]);
//! - `AzureStorage.DataLake(endpoint, options?)`: the files under a Data Lake URL
//!   (`https://<account>.dfs.core.windows.net/<filesystem>/<folder>`), a flat list, or a folder
//!   tree with `HierarchicalNavigation = true`;
//! - `AzureStorage.BlobContents(url)` and `AzureStorage.DataLakeContents(url)`: one blob's or
//!   file's bytes.
//!
//! Requests carry Shared Key signatures made with the account key ([`sign`]), a Microsoft Entra
//! access token as a bearer token, a shared access signature appended to the query string (over
//! HTTPS only, or to a loopback emulator), or nothing (anonymous): the caller provides the credential
//! ([`CredentialProvider`]); this crate never signs in by itself. Every exchange is bounded in
//! time, bytes, pages and rows. No real storage account has been reached yet: the REST API is
//! implemented from Microsoft Learn and tested against the fake server of [`fake`]. See
//! `docs/formats/azure-storage.md`.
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
mod files;
pub mod sign;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use bicraft_data::connect::{Arg, ConnectError, ConnectErrorKind, Connector, Source};

pub use answer::{read_blobs, read_containers, read_error, read_paths};

/// The environment variables the engine's default credential and [`Settings::from_env`] read.
pub const KEY_ENV: &str = "BICRAFT_AZURE_STORAGE_KEY";
pub const TOKEN_ENV: &str = "BICRAFT_AZURE_STORAGE_TOKEN";
pub const CA_FILE_ENV: &str = "BICRAFT_AZURE_STORAGE_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_AZURE_STORAGE_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_AZURE_STORAGE_ENCRYPT";

/// The M functions this connector runs.
pub const FUNCTIONS: [&str; 4] = [
    "AzureStorage.Blobs",
    "AzureStorage.BlobContents",
    "AzureStorage.DataLake",
    "AzureStorage.DataLakeContents",
];

/// The Storage REST API version every request names (`x-ms-version`): it lists `Creation-Time`
/// and accepts Microsoft Entra bearer tokens (Learn, *Versioning for Azure Storage*).
pub const API_VERSION: &str = "2021-12-02";

/// The default suffix of an account's endpoints (`<account>.blob.core.windows.net`).
pub const DNS_SUFFIX: &str = "core.windows.net";

/// Longest token accepted, in bytes.
const MAX_TOKEN: usize = 16 * 1024;
/// Largest account key accepted, decoded (Azure's keys are 64 bytes).
const MAX_KEY: usize = 1024;

/// An account key (Shared Key), decoded from base64. Its `Debug` output hides it.
#[derive(Clone)]
pub struct AccountKey(Arc<[u8]>);

impl AccountKey {
    /// A key as the portal shows it: base64, 1 to 1024 bytes decoded.
    pub fn new(text: &str) -> Result<Self, String> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(text.trim())
            .map_err(|_| "an Azure Storage account key is base64 text".to_string())?;
        if bytes.is_empty() || bytes.len() > MAX_KEY {
            return Err(format!("an Azure Storage account key is 1 to {MAX_KEY} bytes"));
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

/// A Microsoft Entra access token for Azure Storage. Its `Debug` output hides it; it has no
/// `Display`.
#[derive(Clone)]
pub struct Token(Arc<str>);

impl Token {
    /// A token as typed: trimmed, 1 to 16 KiB of visible ASCII (it travels in an HTTP header).
    pub fn new(text: &str) -> Result<Self, String> {
        let t = text.trim();
        if t.is_empty() || t.len() > MAX_TOKEN || !t.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(format!(
                "an Azure Storage access token is 1 to {MAX_TOKEN} visible ASCII characters"
            ));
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

/// Most parameters of a shared access signature.
const MAX_SAS_PARAMS: usize = 64;

/// A shared access signature (SAS): the query string the portal or a tool gives (`sv=…&sig=…`,
/// Learn, *Grant limited access to data with shared access signatures*), appended to each
/// request's URL as given (its values stay percent-encoded). Its `Debug` output hides it; it has
/// no `Display`.
#[derive(Clone)]
pub struct Sas(Arc<[(String, String)]>);

impl Sas {
    /// A token as pasted, with or without its leading `?`: `name=value` parameters joined by `&`,
    /// one of them a non-empty `sig`, at most 16 KiB of visible ASCII.
    pub fn new(text: &str) -> Result<Self, String> {
        let t = text.trim();
        let t = t.strip_prefix('?').unwrap_or(t);
        let bad = || {
            "a shared access signature is the token's query string (sv=…&…&sig=…), with or without its leading ?, \
             not a URL"
                .to_string()
        };
        if t.is_empty()
            || t.len() > MAX_TOKEN
            || !t.bytes().all(|b| b.is_ascii_graphic())
            || t.contains('#')
            || t.contains("://")
        {
            return Err(bad());
        }
        let mut pairs: Vec<(String, String)> = Vec::new();
        for part in t.split('&').filter(|p| !p.is_empty()) {
            let (n, v) = part.split_once('=').ok_or_else(bad)?;
            if n.is_empty() || n.contains(['=', '?']) || pairs.iter().any(|(m, _)| m.eq_ignore_ascii_case(n))
            {
                return Err(bad());
            }
            if pairs.len() >= MAX_SAS_PARAMS {
                return Err(format!(
                    "a shared access signature has at most {MAX_SAS_PARAMS} parameters"
                ));
            }
            pairs.push((n.to_string(), v.to_string()));
        }
        if !pairs.iter().any(|(n, v)| n == "sig" && !v.is_empty()) {
            return Err(format!("{}: its signature (sig) is missing", bad()));
        }
        Ok(Self(pairs.into()))
    }

    /// The parameters, as given.
    pub(crate) fn pairs(&self) -> &[(String, String)] {
        &self.0
    }

    /// `message` with the token's values masked, so no error shows the signature.
    pub(crate) fn scrub(&self, message: &str) -> String {
        let mut m = message.to_string();
        for (_, v) in self.0.iter() {
            if v.len() >= 4 {
                m = m.replace(v.as_str(), "***");
                let decoded = decode_segment(v);
                if decoded.len() >= 4 {
                    m = m.replace(decoded.as_str(), "***");
                }
            }
        }
        m
    }
}

impl std::fmt::Debug for Sas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sas(***)")
    }
}

/// How requests to an account are authorized (Learn, *Authorize requests to Azure Storage*).
#[derive(Debug, Clone)]
pub enum Credential {
    /// Shared Key, signed with the account key.
    Key(AccountKey),
    /// A Microsoft Entra access token (`Authorization: Bearer`).
    Token(Token),
    /// A shared access signature, appended to each request's query string.
    Sas(Sas),
    /// No authorization: public containers only.
    Anonymous,
}

impl Credential {
    /// `key`, `token`, `sas` or `anonymous`.
    pub fn kind(&self) -> &'static str {
        match self {
            Credential::Key(_) => "key",
            Credential::Token(_) => "token",
            Credential::Sas(_) => "sas",
            Credential::Anonymous => "anonymous",
        }
    }
}

/// Where the credential of an account comes from, asked with the account's [`key`] when the
/// first request runs (`Err`: why there is none, shown to the user).
pub type CredentialProvider = Arc<dyn Fn(&str) -> Result<Credential, String> + Send + Sync>;

/// How the connector connects.
#[derive(Debug, Clone)]
pub struct Settings {
    pub connect_timeout: Duration,
    /// Longest time one request may take, its whole answer read.
    pub request_timeout: Duration,
    /// HTTPS only (the default); false also accepts `http://` URLs (tests, the storage emulator).
    pub encrypt: bool,
    /// Accept any server certificate (still encrypted, but not authenticated).
    pub trust_server_certificate: bool,
    /// Trusted CA certificates (DER) in place of the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// Largest answer of one listing page (bytes).
    pub max_page_bytes: u64,
    /// Most pages of one listing.
    pub max_pages: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(10 * 60),
            encrypt: true,
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            max_page_bytes: 16 << 20,
            max_pages: 10_000,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_AZURE_STORAGE_CA_FILE` (a PEM file of CA certificates),
    /// `BICRAFT_AZURE_STORAGE_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and
    /// `BICRAFT_AZURE_STORAGE_ENCRYPT` (`0`/`false`: plain HTTP allowed) applied.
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

/// Which endpoint of an account a bare account name means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Blob,
    Dfs,
}

/// Where an account argument or URL points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// `https` (else `http`).
    pub tls: bool,
    /// The host in lower case (an IPv6 address without brackets).
    pub host: String,
    pub port: u16,
    /// The account name in lower case.
    pub account: String,
    /// The account is the URL's first path segment (the storage emulator's form, used for an IP
    /// address or `localhost`), not the host's first label.
    pub path_style: bool,
    /// The path after the account (path style) or the host: container or filesystem, then
    /// folders and file, decoded.
    pub segments: Vec<String>,
}

impl Endpoint {
    /// `scheme://host:port` plus `/account` in path style: what request paths follow.
    fn base(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let scheme = if self.tls { "https" } else { "http" };
        let default = if self.tls { 443 } else { 80 };
        let port = if self.port == default {
            String::new()
        } else {
            format!(":{}", self.port)
        };
        let account = if self.path_style {
            format!("/{}", self.account)
        } else {
            String::new()
        };
        format!("{scheme}://{host}{port}{account}")
    }

    /// The URL of `segments` (container, folders, name) under the account, for `Folder Path`.
    fn url_of(&self, segments: &[&str]) -> String {
        let mut u = self.base();
        for s in segments {
            u.push('/');
            u.push_str(&encode_segment(s));
        }
        u
    }
}

fn valid_account(name: &str) -> bool {
    (1..=63).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn bad_account(text: &str) -> String {
    format!(
        "`{}` is not an Azure Storage account (an account name, or a URL https://<account>.blob.core.windows.net \
         or https://<account>.dfs.core.windows.net/<filesystem>)",
        text.trim().chars().take(80).collect::<String>()
    )
}

/// Reads an account argument: an account name (`contoso`: the endpoint of `service` on
/// `core.windows.net`), or a URL `https://<account>.<service>.<suffix>[/path]`, or a path-style
/// URL `http://127.0.0.1:10000/<account>[/path]` (an IP address or `localhost`, as the storage
/// emulator is addressed). No query string (no SAS) or user info.
pub fn endpoint(text: &str, service: Service) -> Result<Endpoint, String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let (tls, rest) = if let Some(r) = lower.strip_prefix("https://") {
        (true, t.get(t.len().saturating_sub(r.len())..).unwrap_or(r))
    } else if let Some(r) = lower.strip_prefix("http://") {
        (false, t.get(t.len().saturating_sub(r.len())..).unwrap_or(r))
    } else if lower.contains("://") {
        return Err(bad_account(text));
    } else if valid_account(t) {
        let svc = match service {
            Service::Blob => "blob",
            Service::Dfs => "dfs",
        };
        return Ok(Endpoint {
            tls: true,
            host: format!("{lower}.{svc}.{DNS_SUFFIX}"),
            port: 443,
            account: lower,
            path_style: false,
            segments: Vec::new(),
        });
    } else if t.contains('.') && !t.contains(['/', '\\', ' ']) {
        (true, t)
    } else {
        return Err(bad_account(text));
    };
    if rest.contains(['?', '#']) {
        return Err(format!(
            "{}: a URL with a query string is not read; enter a shared access signature as the account's \
             credential (authentication sas), not in the URL",
            bad_account(text)
        ));
    }
    let (authority, path) = match rest.find('/') {
        Some(i) => (rest.get(..i).unwrap_or(rest), rest.get(i..).unwrap_or("")),
        None => (rest, ""),
    };
    if authority.contains('@') || authority.is_empty() {
        return Err(bad_account(text));
    }
    let (host, port) = bicraft_data::wire::host_port(authority, "Azure Storage", if tls { 443 } else { 80 })?;
    let host = host.to_ascii_lowercase();
    let mut segments: Vec<String> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(decode_segment)
        .collect();
    let path_style = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok();
    let account = if path_style {
        if segments.is_empty() {
            return Err(format!(
                "{}: a URL on an IP address or localhost names the account first (http://127.0.0.1:10000/<account>)",
                bad_account(text)
            ));
        }
        segments.remove(0).to_ascii_lowercase()
    } else {
        host.split('.').next().unwrap_or("").to_string()
    };
    if !valid_account(&account) {
        return Err(bad_account(text));
    }
    Ok(Endpoint {
        tls,
        host,
        port,
        account,
        path_style,
        segments,
    })
}

/// The name credentials and privacy levels key an account by: the account name in lower case;
/// `host:port/account` in path style.
pub fn key(text: &str) -> String {
    match endpoint(text, Service::Blob) {
        Ok(e) if e.path_style => {
            let host = if e.host.contains(':') {
                format!("[{}]", e.host)
            } else {
                e.host
            };
            format!("{host}:{}/{}", e.port, e.account)
        }
        Ok(e) => e.account,
        Err(_) => text.trim().to_ascii_lowercase(),
    }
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

/// A percent-encoded path segment or query value decoded (invalid UTF-8 replaced, a stray `%`
/// kept).
pub fn decode_segment(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        let hex = |j: usize| b.get(j).and_then(|x| char::from(*x).to_digit(16));
        match (c, hex(i.saturating_add(1)), hex(i.saturating_add(2))) {
            (b'%', Some(h), Some(l)) => {
                out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
                i = i.saturating_add(3);
            }
            _ => {
                out.push(c);
                i = i.saturating_add(1);
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// The options record of a call: Learn's `BlockSize`, `RequestSize` and `ConcurrentRequests`
/// (numbers, accepted: bicraft reads one request at a time) and, for `AzureStorage.DataLake`,
/// `HierarchicalNavigation`. Returns the latter.
fn options(function: &str, v: Option<&Arg>) -> Result<bool, ConnectError> {
    let fields = match v {
        None | Some(Arg::Null) => return Ok(false),
        Some(Arg::Record(f)) => f,
        Some(_) => return Err(unsupported(format!("{function}: the options must be a record"))),
    };
    let mut hierarchical = false;
    for (name, v) in fields {
        match (name.as_str(), v) {
            (_, Arg::Null) => {}
            ("BlockSize" | "RequestSize" | "ConcurrentRequests", Arg::Number(n))
                if n.fract() == 0.0 && *n >= 1.0 && n.is_finite() => {}
            ("BlockSize" | "RequestSize" | "ConcurrentRequests", _) => {
                return Err(unsupported(format!(
                    "{function}: {name} must be a positive whole number"
                )));
            }
            ("HierarchicalNavigation", Arg::Logical(b)) if function == "AzureStorage.DataLake" => {
                hierarchical = *b;
            }
            ("HierarchicalNavigation", Arg::Logical(_)) => {
                return Err(unsupported(format!(
                    "{function}: HierarchicalNavigation is an option of AzureStorage.DataLake"
                )));
            }
            ("HierarchicalNavigation", _) => {
                return Err(unsupported(format!(
                    "{function}: HierarchicalNavigation must be true or false"
                )));
            }
            (other, _) => {
                return Err(unsupported(format!(
                    "{function}: the option `{other}` is not supported by bicraft"
                )));
            }
        }
    }
    Ok(hierarchical)
}

/// The text first argument of a call, and its options.
fn arguments<'a>(function: &str, args: &'a [Arg]) -> Result<(&'a str, bool), ConnectError> {
    if args.len() > 2 {
        return Err(unsupported(format!(
            "{function} takes an account or URL and an options record"
        )));
    }
    let text = match args.first() {
        Some(Arg::Text(t)) => t.as_str(),
        _ => {
            return Err(unsupported(format!(
                "{function}: the account or URL must be text"
            )));
        }
    };
    Ok((text, options(function, args.get(1))?))
}

/// The connector.
pub struct AzStorageConnector {
    credentials: CredentialProvider,
    settings: Settings,
}

impl AzStorageConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
        }
    }

    /// The account of a call's first argument, checked against the settings.
    fn account(&self, function: &str, text: &str, service: Service) -> Result<files::Account, ConnectError> {
        let e = endpoint(text, service).map_err(|m| unsupported(format!("{function}: {m}")))?;
        if !e.tls && self.settings.encrypt {
            return Err(unsupported(format!(
                "{function}: `{}` is plain HTTP; Azure Storage is reached over HTTPS (set {ENCRYPT_ENV}=0 for a local \
                 emulator)",
                text.trim().chars().take(80).collect::<String>()
            )));
        }
        files::Account::new(e, &self.settings, Arc::clone(&self.credentials), text)
    }
}

impl Connector for AzStorageConnector {
    fn name(&self) -> &'static str {
        "azurestorage"
    }

    fn handles(&self, function: &str) -> bool {
        FUNCTIONS.contains(&function)
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let (text, hierarchical) = arguments(function, args)?;
        match function {
            "AzureStorage.Blobs" => {
                let a = self.account(function, text, Service::Blob)?;
                if !a.endpoint.segments.is_empty() {
                    return Err(unsupported(format!(
                        "{function}: give the account, not a container or blob (Learn: container-level \
                         connections are not supported)"
                    )));
                }
                Ok(Box::new(files::Call::blobs(a)))
            }
            "AzureStorage.DataLake" => {
                let a = self.account(function, text, Service::Dfs)?;
                if a.endpoint.segments.is_empty() {
                    return Err(unsupported(format!(
                        "{function}: give the URL of a filesystem (container), \
                         https://<account>.dfs.core.windows.net/<filesystem>[/<folder>]"
                    )));
                }
                Ok(Box::new(files::Call::data_lake(a, hierarchical)))
            }
            _ => Err(unsupported(format!("`{function}` returns a binary value"))),
        }
    }

    fn returns_binary(&self, function: &str) -> bool {
        matches!(
            function,
            "AzureStorage.BlobContents" | "AzureStorage.DataLakeContents"
        )
    }

    fn contents(&self, function: &str, args: &[Arg], max_bytes: usize) -> Result<Vec<u8>, ConnectError> {
        let (text, _) = arguments(function, args)?;
        let service = if function == "AzureStorage.DataLakeContents" {
            Service::Dfs
        } else {
            Service::Blob
        };
        let a = self.account(function, text, service)?;
        if a.endpoint.segments.len() < 2 {
            return Err(unsupported(format!(
                "{function}: give the URL of a blob or file (https://<account>.{}.core.windows.net/<container>/<name>)",
                if service == Service::Dfs { "dfs" } else { "blob" }
            )));
        }
        let segments = a.endpoint.segments.clone();
        a.read(&segments, max_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints() {
        let e = endpoint("Contoso", Service::Blob).unwrap();
        assert_eq!(e.host, "contoso.blob.core.windows.net");
        assert_eq!((e.account.as_str(), e.port, e.tls), ("contoso", 443, true));
        let e = endpoint(
            "https://contoso.dfs.core.windows.net/raw/sales%20eu/",
            Service::Dfs,
        )
        .unwrap();
        assert_eq!(e.account, "contoso");
        assert_eq!(e.segments, ["raw", "sales eu"]);
        assert_eq!(
            e.url_of(&["raw", "a b"]),
            "https://contoso.dfs.core.windows.net/raw/a%20b"
        );
        let e = endpoint("http://127.0.0.1:10000/devstoreaccount1/c", Service::Blob).unwrap();
        assert!(e.path_style);
        assert_eq!(e.account, "devstoreaccount1");
        assert_eq!(e.base(), "http://127.0.0.1:10000/devstoreaccount1");
        assert_eq!(
            key("http://127.0.0.1:10000/DevStoreAccount1"),
            "127.0.0.1:10000/devstoreaccount1"
        );
        assert_eq!(key("https://Contoso.blob.core.windows.net/"), "contoso");
        assert_eq!(key("contoso"), key("https://contoso.dfs.core.windows.net/fs"));
        for bad in [
            "",
            "a b",
            "https://contoso.blob.core.windows.net/c?sv=2020&sig=x",
            "ftp://contoso",
            "https://user@contoso.blob.core.windows.net",
            "http://127.0.0.1:10000",
            "https://-.blob.core.windows.net",
        ] {
            assert!(endpoint(bad, Service::Blob).is_err(), "{bad}");
        }
    }

    #[test]
    fn secrets_hidden() {
        let k = AccountKey::new("aHVudGVyMg==").unwrap();
        assert!(!format!("{k:?}").contains("aHVudGVyMg"));
        assert!(AccountKey::new("not base64!").is_err());
        let t = Token::new("hunter2").unwrap();
        assert!(!format!("{:?}", Credential::Token(t)).contains("hunter2"));
    }

    #[test]
    fn checked_options() {
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert!(
            options(
                "AzureStorage.DataLake",
                Some(&rec(vec![("HierarchicalNavigation", Arg::Logical(true))]))
            )
            .unwrap()
        );
        assert!(
            !options(
                "AzureStorage.Blobs",
                Some(&rec(vec![("BlockSize", Arg::Number(4.0))]))
            )
            .unwrap()
        );
        for bad in [
            rec(vec![("HierarchicalNavigation", Arg::Logical(true))]),
            rec(vec![("RequestSize", Arg::Number(-1.0))]),
            rec(vec![("Timeout", Arg::Duration(1))]),
            Arg::Number(1.0),
        ] {
            assert!(options("AzureStorage.Blobs", Some(&bad)).is_err(), "{bad:?}");
        }
    }
}
