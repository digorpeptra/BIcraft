//! L3: the Amazon S3 connector of BIcraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["amazons3"]`), it runs `AmazonS3.Storage(url?, roleArn?,
//! options?)`, the function of Power Query's Amazon S3 connector (Microsoft Learn, *Amazon S3*,
//! Preview), over S3's REST API ([`client`]):
//!
//! - without a URL (or with a regional endpoint and no bucket, `https://s3.us-east-2.amazonaws.com`):
//!   the buckets the access key owns (`Name`, `Data`), as Learn describes a blank URL, each `Data`
//!   the bucket's top folder;
//! - with a bucket URL (`https://<bucket>.s3.<region>.amazonaws.com[/folder/]`, or path style
//!   `https://s3.<region>.amazonaws.com/<bucket>[/folder/]`): one folder level of the bucket,
//!   its folders (the keys' common prefixes) first, then its objects, with the columns of a
//!   folder's files (`Content`, `Name`, `Extension`, `Date accessed`, `Date modified`,
//!   `Date created`, `Attributes`, `Folder Path`); a folder's `Content` is the next level's table,
//!   an object's `Content` its bytes, each read when used ([`files`]). Learn documents no
//!   Navigator for this connector: this folder shape is BIcraft's own, the one of
//!   `AzureStorage.DataLake` with `HierarchicalNavigation = true`.
//!
//! Requests carry AWS Signature Version 4 signatures ([`bicraft_sigv4`]) made with an access key
//! (key id, secret access key, optional session token) the caller provides
//! ([`CredentialProvider`]); the region comes from the URL. `roleArn`, which Learn ties to
//! Microsoft Entra ID authentication, is refused with that reason, and so is any option (Learn
//! documents none). Every exchange is bounded in time, bytes, pages and rows. No real bucket has
//! been reached yet: the REST API is implemented from AWS's public API reference and tested
//! against the fake server of [`fake`]. See `docs/formats/amazon-s3.md`.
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

#[cfg(feature = "fake-server")]
pub mod fake;

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{Arg, ConnectError, ConnectErrorKind, Connector, Source};

pub use answer::{read_buckets, read_error, read_objects};
pub use bicraft_sigv4::AccessKey;

/// The M function this connector runs.
pub const FUNCTION: &str = "AmazonS3.Storage";

/// The source a call without a URL reaches (the buckets of the access key), as credentials and
/// privacy levels name it.
pub const SOURCE: &str = "AmazonS3";

/// The environment variables the engine's default credential and [`Settings::from_env`] read.
pub const KEY_ID_ENV: &str = "BICRAFT_AMAZON_S3_ACCESS_KEY_ID";
pub const SECRET_ENV: &str = "BICRAFT_AMAZON_S3_SECRET_ACCESS_KEY";
pub const SESSION_TOKEN_ENV: &str = "BICRAFT_AMAZON_S3_SESSION_TOKEN";
pub const ENDPOINT_ENV: &str = "BICRAFT_AMAZON_S3_ENDPOINT";
pub const CA_FILE_ENV: &str = "BICRAFT_AMAZON_S3_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_AMAZON_S3_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_AMAZON_S3_ENCRYPT";

/// The endpoint of the bucket listing when no URL names one: S3's global endpoint, in US East
/// (N. Virginia) (AWS, *Virtual hosting of general purpose buckets*).
pub const GLOBAL_ENDPOINT: &str = "https://s3.amazonaws.com";
/// The region of the global endpoint and of the legacy `<bucket>.s3.amazonaws.com` hosts.
pub const DEFAULT_REGION: &str = "us-east-1";

const AWS_SUFFIX: &str = ".amazonaws.com";

/// Where the access key of a source comes from, asked with the source's [`key`] when the first
/// request runs (`Err`: why there is none, shown to the user).
pub type CredentialProvider = Arc<dyn Fn(&str) -> Result<AccessKey, String> + Send + Sync>;

/// How the connector connects.
#[derive(Debug, Clone)]
pub struct Settings {
    pub connect_timeout: Duration,
    /// Longest time one request may take, its whole answer read.
    pub request_timeout: Duration,
    /// HTTPS only (the default); false also accepts `http://` URLs (tests, a local server).
    pub encrypt: bool,
    /// Accept any server certificate (still encrypted, but not authenticated).
    pub trust_server_certificate: bool,
    /// Trusted CA certificates (DER) in place of the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// The endpoint a call without a URL lists the buckets of ([`GLOBAL_ENDPOINT`] when `None`).
    pub endpoint: Option<String>,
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
            endpoint: None,
            max_page_bytes: 16 << 20,
            max_pages: 10_000,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_AMAZON_S3_ENDPOINT`, `_CA_FILE` (a PEM file of CA
    /// certificates), `_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and `_ENCRYPT` (`0`/`false`: plain
    /// HTTP allowed) applied.
    pub fn from_env() -> Result<Self, String> {
        let mut s = Self::default();
        if let Ok(v) = bicraft_env::var(TRUST_ENV) {
            s.trust_server_certificate = bicraft_data::wire::flag(&v).unwrap_or(false);
        }
        if let Ok(v) = bicraft_env::var(ENCRYPT_ENV) {
            s.encrypt =
                bicraft_data::wire::flag(&v).ok_or_else(|| format!("{ENCRYPT_ENV}: expected 1 or 0"))?;
        }
        if let Ok(v) = bicraft_env::var(ENDPOINT_ENV).map(|v| v.trim().to_string())
            && !v.is_empty()
        {
            let l = location(&v).map_err(|e| format!("{ENDPOINT_ENV}: {e}"))?;
            if l.bucket.is_some() {
                return Err(format!("{ENDPOINT_ENV}: give an endpoint, not a bucket"));
            }
            s.endpoint = Some(v);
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

/// A host requests go to, and the region they are signed for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// `https` (else `http`).
    pub tls: bool,
    /// The host in lower case (an IPv6 address without brackets).
    pub host: String,
    pub port: u16,
    pub region: String,
}

impl Endpoint {
    /// `host[:port]`, the port when it is not the scheme's (the `Host` header's value).
    pub fn authority(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == if self.tls { 443 } else { 80 } {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }

    /// `scheme://host[:port]`.
    pub fn origin(&self) -> String {
        format!(
            "{}://{}",
            if self.tls { "https" } else { "http" },
            self.authority()
        )
    }

    /// An AWS endpoint (`*.amazonaws.com`), not a local server.
    fn is_aws(&self) -> bool {
        self.host.ends_with(AWS_SUFFIX)
    }
}

/// What a URL argument names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub endpoint: Endpoint,
    /// The bucket, when the URL names one.
    pub bucket: Option<String>,
    /// The bucket is the path's first segment (path style), not the host's first labels.
    pub path_style: bool,
    /// The folder under the bucket, decoded, empty or ending with `/`.
    pub prefix: String,
}

/// One bucket's requests: where they go and how its objects are addressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub endpoint: Endpoint,
    pub bucket: String,
    pub path_style: bool,
}

impl Target {
    /// The URI-encoded request path of `key` (empty: the bucket itself), `/` kept.
    pub fn path(&self, key: &str) -> String {
        let key = bicraft_sigv4::uri_encode(key, false);
        if self.path_style {
            let bucket = bicraft_sigv4::uri_encode(&self.bucket, true);
            if key.is_empty() {
                format!("/{bucket}")
            } else {
                format!("/{bucket}/{key}")
            }
        } else {
            format!("/{key}")
        }
    }

    /// The URL of `key` (a folder's prefix or an object's key).
    pub fn url(&self, key: &str) -> String {
        let path = self.path(key);
        let path = if self.path_style && key.is_empty() {
            format!("{path}/")
        } else {
            path
        };
        format!("{}{path}", self.endpoint.origin())
    }

    /// A bucket of the listing at `listing` (its region when the listing gives it): virtual-hosted
    /// on AWS (`<bucket>.s3.<region>.amazonaws.com`), path style on the regional endpoint for a
    /// name that is not one DNS label without dots, path style on a local server.
    fn listed(listing: &Endpoint, name: &str, region: Option<&str>) -> Self {
        let region = region
            .filter(|r| valid_region(r))
            .unwrap_or(&listing.region)
            .to_string();
        if !listing.is_aws() {
            return Self {
                endpoint: Endpoint {
                    region,
                    ..listing.clone()
                },
                bucket: name.to_string(),
                path_style: true,
            };
        }
        let virtual_host = valid_bucket(name) && !name.contains('.');
        Self {
            endpoint: Endpoint {
                tls: listing.tls,
                host: if virtual_host {
                    format!("{name}.s3.{region}{AWS_SUFFIX}")
                } else {
                    format!("s3.{region}{AWS_SUFFIX}")
                },
                port: if listing.tls { 443 } else { 80 },
                region,
            },
            bucket: name.to_string(),
            path_style: !virtual_host,
        }
    }
}

/// A bucket name of today's rules: 3 to 63 lower-case letters, digits, dots and hyphens,
/// starting and ending with a letter or digit.
pub fn valid_bucket(name: &str) -> bool {
    let b = name.as_bytes();
    (3..=63).contains(&b.len())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'.' || *c == b'-')
        && b.first().is_some_and(u8::is_ascii_alphanumeric)
        && b.last().is_some_and(u8::is_ascii_alphanumeric)
}

/// A bucket name a listing may give (older buckets of US East allowed capitals and `_`): 1 to 255
/// letters, digits, `.`, `-` and `_`.
fn listed_bucket(name: &str) -> bool {
    (1..=255).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
}

fn valid_region(r: &str) -> bool {
    (1..=64).contains(&r.len())
        && r.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn bad_url(text: &str) -> String {
    format!(
        "`{}` is not an Amazon S3 URL (https://<bucket>.s3.<region>.amazonaws.com[/folder/], \
         https://s3.<region>.amazonaws.com[/<bucket>/folder/], or http://127.0.0.1:<port>/<bucket> for a local server)",
        text.trim().chars().take(80).collect::<String>()
    )
}

/// A percent-encoded URL path decoded (invalid UTF-8 replaced, a stray `%` kept).
fn decode(text: &str) -> String {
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

/// A folder path as a prefix: decoded, ending with `/` unless empty.
fn prefix_of(path: &str) -> String {
    let mut p = decode(path);
    if !p.is_empty() && !p.ends_with('/') {
        p.push('/');
    }
    p
}

/// Reads a URL argument (AWS, *Virtual hosting of general purpose buckets*): a virtual-hosted
/// URL `https://<bucket>.s3[.dualstack].<region>.amazonaws.com/<folder>/` (no region: the legacy
/// global host, US East), the older `<bucket>.s3-<region>.amazonaws.com`, a path-style URL
/// `https://s3.<region>.amazonaws.com/<bucket>/<folder>/` or one naming no bucket (a regional
/// endpoint, whose buckets are listed), or a path-style URL on an IP address or `localhost` (a
/// local server, signed for US East). No query string, fragment or user info; `s3://` is not read.
pub fn location(text: &str) -> Result<Location, String> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    let (tls, rest) = if let Some(r) = lower.strip_prefix("https://") {
        (true, t.get(t.len().saturating_sub(r.len())..).unwrap_or(r))
    } else if let Some(r) = lower.strip_prefix("http://") {
        (false, t.get(t.len().saturating_sub(r.len())..).unwrap_or(r))
    } else if lower.starts_with("s3://") {
        return Err(format!(
            "{}: an s3:// URI names no region; give the bucket's https URL",
            bad_url(text)
        ));
    } else {
        return Err(bad_url(text));
    };
    if rest.contains(['?', '#']) {
        return Err(format!(
            "{}: a URL with a query string is not read",
            bad_url(text)
        ));
    }
    let (authority, path) = match rest.find('/') {
        Some(i) => (
            rest.get(..i).unwrap_or(rest),
            rest.get(i.saturating_add(1)..).unwrap_or(""),
        ),
        None => (rest, ""),
    };
    if authority.contains('@') || authority.is_empty() {
        return Err(bad_url(text));
    }
    let (host, port) = bicraft_data::wire::host_port(authority, "Amazon S3", if tls { 443 } else { 80 })?;
    let host = host.to_ascii_lowercase();
    let local = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok();
    let (bucket_label, region) = if local {
        (String::new(), DEFAULT_REGION.to_string())
    } else {
        let Some(labels) = host.strip_suffix(AWS_SUFFIX) else {
            return Err(format!(
                "{}: BIcraft reaches AWS's endpoints (*.amazonaws.com) or a local server",
                bad_url(text)
            ));
        };
        let labels: Vec<&str> = labels.split('.').collect();
        let Some(i) = labels.iter().position(|l| *l == "s3" || l.starts_with("s3-")) else {
            return Err(bad_url(text));
        };
        let after: Vec<&str> = labels.get(i.saturating_add(1)..).unwrap_or(&[]).to_vec();
        let s3 = labels.get(i).copied().unwrap_or("s3");
        let region = match s3.strip_prefix("s3-") {
            Some(r) if after.is_empty() => {
                if r == "external-1" {
                    DEFAULT_REGION.to_string()
                } else {
                    r.to_string()
                }
            }
            Some(_) => return Err(bad_url(text)),
            None => {
                let after: Vec<&str> = after.into_iter().filter(|l| *l != "dualstack").collect();
                match after.as_slice() {
                    [] => DEFAULT_REGION.to_string(),
                    [r] => (*r).to_string(),
                    _ => return Err(bad_url(text)),
                }
            }
        };
        if !valid_region(&region) {
            return Err(bad_url(text));
        }
        (labels.get(..i).unwrap_or(&[]).join("."), region)
    };
    let endpoint = Endpoint {
        tls,
        host,
        port,
        region,
    };
    let check = |b: String| {
        if valid_bucket(&b) {
            Ok(b)
        } else {
            Err(format!(
                "`{}` is not a bucket name (3 to 63 lower-case letters, digits, dots and hyphens)",
                b.chars().take(80).collect::<String>()
            ))
        }
    };
    if !bucket_label.is_empty() {
        return Ok(Location {
            endpoint,
            bucket: Some(check(bucket_label)?),
            path_style: false,
            prefix: prefix_of(path),
        });
    }
    let (first, tail) = path.split_once('/').unwrap_or((path, ""));
    let bucket = if first.is_empty() {
        if !tail.is_empty() {
            return Err(bad_url(text));
        }
        None
    } else {
        Some(check(decode(first))?)
    };
    Ok(Location {
        endpoint,
        bucket,
        path_style: true,
        prefix: prefix_of(tail),
    })
}

impl Location {
    /// The bucket's requests: as the URL addresses it, except a name with dots over HTTPS, which
    /// goes path style to the regional endpoint (AWS: the wildcard certificate of virtual hosts
    /// does not match such names).
    fn target(&self) -> Option<Target> {
        let bucket = self.bucket.clone()?;
        if !self.path_style && self.endpoint.tls && bucket.contains('.') {
            return Some(Target {
                endpoint: Endpoint {
                    host: format!("s3.{}{AWS_SUFFIX}", self.endpoint.region),
                    ..self.endpoint.clone()
                },
                bucket,
                path_style: true,
            });
        }
        Some(Target {
            endpoint: self.endpoint.clone(),
            bucket,
            path_style: self.path_style,
        })
    }
}

/// The name credentials key a call by: [`SOURCE`] without a URL (or with [`SOURCE`] itself, as
/// Data source settings name that source); else the bucket's URL without
/// its folder (`https://<bucket>.s3.<region>.amazonaws.com`, `https://s3.<region>.amazonaws.com/<bucket>`),
/// or the endpoint's origin when the URL names no bucket.
pub fn key(url: Option<&str>) -> String {
    let Some(t) = url
        .map(str::trim)
        .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case(SOURCE))
    else {
        return SOURCE.to_string();
    };
    match location(t) {
        Ok(l) => match (&l.bucket, l.path_style) {
            (Some(b), true) => format!("{}/{b}", l.endpoint.origin()),
            _ => l.endpoint.origin(),
        },
        Err(_) => t.to_ascii_lowercase(),
    }
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// The arguments of `AmazonS3.Storage(url?, roleArn?, options?)`: the URL, if any.
fn arguments(args: &[Arg]) -> Result<Option<&str>, ConnectError> {
    if args.len() > 3 {
        return Err(unsupported(format!(
            "{FUNCTION} takes a URL, a role ARN and an options record"
        )));
    }
    let url = match args.first() {
        None | Some(Arg::Null) => None,
        Some(Arg::Text(t)) if t.trim().is_empty() => None,
        Some(Arg::Text(t)) => Some(t.as_str()),
        Some(_) => return Err(unsupported(format!("{FUNCTION}: the URL must be text or null"))),
    };
    match args.get(1) {
        None | Some(Arg::Null) => {}
        Some(Arg::Text(t)) if t.trim().is_empty() => {}
        Some(Arg::Text(_)) => {
            return Err(unsupported(format!(
                "{FUNCTION}: a role ARN is not run by BIcraft: Microsoft Learn ties RoleARN to Microsoft Entra ID \
                 authentication, and BIcraft signs with an access key (leave roleArn null)"
            )));
        }
        Some(_) => {
            return Err(unsupported(format!(
                "{FUNCTION}: the role ARN must be text or null"
            )));
        }
    }
    match args.get(2) {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            if let Some((name, _)) = fields.iter().find(|(_, v)| !matches!(v, Arg::Null)) {
                return Err(unsupported(format!(
                    "{FUNCTION}: the option `{}` is not supported by BIcraft (Microsoft Learn documents none)",
                    name.chars().take(64).collect::<String>()
                )));
            }
        }
        Some(_) => return Err(unsupported(format!("{FUNCTION}: the options must be a record"))),
    }
    Ok(url)
}

/// The connector.
pub struct AmazonS3Connector {
    credentials: CredentialProvider,
    settings: Settings,
}

impl AmazonS3Connector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
        }
    }

    fn checked(&self, text: &str) -> Result<Location, ConnectError> {
        let l = location(text).map_err(|m| unsupported(format!("{FUNCTION}: {m}")))?;
        if !l.endpoint.tls && self.settings.encrypt {
            return Err(unsupported(format!(
                "{FUNCTION}: `{}` is plain HTTP; Amazon S3 is reached over HTTPS (set {ENCRYPT_ENV}=0 for a local \
                 server)",
                text.trim().chars().take(80).collect::<String>()
            )));
        }
        Ok(l)
    }
}

impl Connector for AmazonS3Connector {
    fn name(&self) -> &'static str {
        "amazons3"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if function != FUNCTION {
            return Err(unsupported(format!("`{function}` is not an Amazon S3 function")));
        }
        let url = arguments(args)?;
        let store = files::Store::new(&self.settings, Arc::clone(&self.credentials), key(url));
        let listing = match url {
            Some(u) => self.checked(u)?,
            None => self.checked(self.settings.endpoint.as_deref().unwrap_or(GLOBAL_ENDPOINT))?,
        };
        Ok(Box::new(match listing.target() {
            Some(target) => files::Call::folder(store, target, listing.prefix),
            None => files::Call::buckets(store, listing.endpoint),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        // a host is case-insensitive; `_` is not in a bucket name of today
        let l = location("https://MyBucket-1.s3.us-east-2.amazonaws.com").unwrap();
        assert_eq!(l.bucket.as_deref(), Some("mybucket-1"));
        assert!(location("https://my_bucket.s3.us-east-2.amazonaws.com").is_err());
        let l = location("https://my-bucket.s3.us-east-2.amazonaws.com/2026/sales%20eu").unwrap();
        assert_eq!(l.bucket.as_deref(), Some("my-bucket"));
        assert_eq!((l.endpoint.region.as_str(), l.path_style), ("us-east-2", false));
        assert_eq!(l.prefix, "2026/sales eu/");
        let l = location("https://my-bucket.s3.amazonaws.com/").unwrap();
        assert_eq!((l.endpoint.region.as_str(), l.prefix.as_str()), ("us-east-1", ""));
        let l = location("https://my-bucket.s3-eu-west-1.amazonaws.com").unwrap();
        assert_eq!(l.endpoint.region, "eu-west-1");
        let l = location("https://my-bucket.s3.dualstack.ap-south-1.amazonaws.com").unwrap();
        assert_eq!(l.endpoint.region, "ap-south-1");
        let l = location("https://s3.us-west-2.amazonaws.com/my.bucket/a/b/").unwrap();
        assert_eq!(l.bucket.as_deref(), Some("my.bucket"));
        assert!(l.path_style);
        assert_eq!(l.prefix, "a/b/");
        let l = location("https://s3.us-west-2.amazonaws.com").unwrap();
        assert_eq!((l.bucket, l.endpoint.region.as_str()), (None, "us-west-2"));
        let l = location("http://127.0.0.1:9000/data/x").unwrap();
        assert_eq!((l.bucket.as_deref(), l.prefix.as_str()), (Some("data"), "x/"));
        assert_eq!(l.endpoint.authority(), "127.0.0.1:9000");
        // a dotted bucket over HTTPS goes path style to its region's endpoint
        let t = location("https://my.bucket.s3.eu-west-3.amazonaws.com/")
            .unwrap()
            .target()
            .unwrap();
        assert_eq!(t.endpoint.host, "s3.eu-west-3.amazonaws.com");
        assert_eq!(t.path("a b/c.csv"), "/my.bucket/a%20b/c.csv");
        assert_eq!(t.url(""), "https://s3.eu-west-3.amazonaws.com/my.bucket/");
        for bad in [
            "",
            "s3://bucket/key",
            "ftp://bucket.s3.amazonaws.com",
            "https://bucket.s3.amazonaws.com/?list-type=2",
            "https://user@bucket.s3.amazonaws.com",
            "https://example.com/bucket",
            "https://bucket.s3.us-east-1.extra.amazonaws.com",
            "https://ab.s3.amazonaws.com",
            "https://s3.amazonaws.com//x",
        ] {
            assert!(location(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn keys_and_listed_buckets() {
        assert_eq!(key(None), SOURCE);
        assert_eq!(key(Some(" ")), SOURCE);
        assert_eq!(key(Some("amazons3")), SOURCE);
        assert_eq!(
            key(Some("https://My-Bucket.s3.us-east-2.amazonaws.com/a/b/")),
            "https://my-bucket.s3.us-east-2.amazonaws.com"
        );
        assert_eq!(
            key(Some("http://127.0.0.1:9000/data/x/")),
            key(Some("http://127.0.0.1:9000/data"))
        );
        let global = location(GLOBAL_ENDPOINT).unwrap().endpoint;
        let t = Target::listed(&global, "sales", Some("eu-west-1"));
        assert_eq!(t.url("2026/"), "https://sales.s3.eu-west-1.amazonaws.com/2026/");
        let t = Target::listed(&global, "Old_Bucket", None);
        assert!(t.path_style);
        assert_eq!(t.endpoint.host, "s3.us-east-1.amazonaws.com");
        let local = location("http://127.0.0.1:9000").unwrap().endpoint;
        assert_eq!(
            Target::listed(&local, "data", Some("evil.example/x")).url(""),
            "http://127.0.0.1:9000/data/"
        );
    }

    #[test]
    fn checked_arguments() {
        assert_eq!(arguments(&[]).unwrap(), None);
        assert_eq!(arguments(&[Arg::Null, Arg::Null]).unwrap(), None);
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert_eq!(
            arguments(&[Arg::Text("u".into()), Arg::Null, rec(vec![])]).unwrap(),
            Some("u")
        );
        for bad in [
            vec![Arg::Number(1.0)],
            vec![Arg::Null, Arg::Text("arn:aws:iam::123456789012:role/r".into())],
            vec![Arg::Null, Arg::Null, rec(vec![("Region", Arg::Text("x".into()))])],
            vec![Arg::Null, Arg::Null, Arg::Number(1.0)],
            vec![Arg::Null, Arg::Null, Arg::Null, Arg::Null],
        ] {
            assert!(arguments(&bad).is_err(), "{bad:?}");
        }
    }
}
