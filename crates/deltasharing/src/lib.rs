//! L3: the Delta Sharing connector of BIcraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["deltasharing"]`), it runs `DeltaSharing.Contents(host,
//! options?)`, the function of Power Query's Delta Sharing connector (Microsoft Learn, *Delta
//! Sharing*: `host` the sharing server's URL, the endpoint of the provider's profile file, and
//! `options[rowLimitHint]`, the Row Limit, 1,000,000 rows by default), over the open Delta Sharing
//! REST protocol (`PROTOCOL.md` of github.com/delta-io/delta-sharing, Apache-2.0):
//!
//! - a navigation table of the shares (`Name`, `Data`, `Kind = "Share"`), each a navigation table
//!   of its schemas (`Kind = "Schema"`), each of its tables (`Kind = "Table"`), navigated by
//!   `Name` and `Kind`, each listing paged by `nextPageToken` ([`table`]). Learn documents no
//!   Navigator for this connector: these kinds are BIcraft's own reading;
//! - a table's rows: its query (`POST …/query` with `limitHint` set to the row limit), the
//!   Parquet files of the answer fetched from their pre-signed URLs (without the token) and read
//!   by `bicraft-parquet`, the Delta schema's types mapped to Power Query types ([`values`]), the
//!   partition columns filled from each file's partition values; at most the row limit, the rows
//!   past it left out as Learn describes.
//!
//! The bearer token comes from the caller ([`CredentialProvider`]), asked by the server's
//! [`key`]; it never appears in an error. Refused by name: OIDC sign-in, change data feed,
//! predicate hints, tables shared in the Delta response format (deletion vectors, column mapping)
//! and Delta types BIcraft does not read (`array`, `map`, `struct`, …). Every exchange is bounded
//! in time, bytes, pages, files and rows. No real sharing server has been reached yet: the
//! protocol is implemented from its public specification and tested against the fake server of
//! [`fake`]. See `docs/formats/delta-sharing.md`.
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
mod table;
pub mod values;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{Arg, ConnectError, ConnectErrorKind, Connector, Source};

pub use answer::{
    Answer, AnswerCaps, AnswerError, read_answer, read_error, read_list, read_profile, read_schema,
};

/// The M function this connector runs.
pub const FUNCTION: &str = "DeltaSharing.Contents";

/// The rows a table gives when the call sets no `rowLimitHint` (Learn: the Row Limit's
/// default).
pub const DEFAULT_ROW_LIMIT: u64 = 1_000_000;

/// The environment variables the engine's default token and [`Settings::from_env`] read.
pub const TOKEN_ENV: &str = "BICRAFT_DELTA_SHARING_TOKEN";
pub const PROFILE_ENV: &str = "BICRAFT_DELTA_SHARING_PROFILE";
pub const CA_FILE_ENV: &str = "BICRAFT_DELTA_SHARING_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_DELTA_SHARING_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_DELTA_SHARING_ENCRYPT";

/// A bearer token; shown nowhere.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(..)")
    }
}

impl Token {
    /// A token of 1 to [`answer::MAX_TOKEN`] bytes without control characters.
    pub fn new(text: &str) -> Option<Self> {
        let t = text.trim();
        (!t.is_empty() && t.len() <= answer::MAX_TOKEN && !t.chars().any(char::is_control))
            .then(|| Self(t.to_string()))
    }

    pub(crate) fn secret(&self) -> &str {
        &self.0
    }

    /// `message` with every occurrence of the token masked.
    pub fn scrub(&self, message: &str) -> String {
        if self.0.len() < 4 {
            return message.to_string();
        }
        message.replace(&self.0, "***")
    }
}

/// Where the bearer token of a sharing server comes from, asked with the server's [`key`] when
/// the first request runs (`Err`: why there is none, shown to the user).
pub type CredentialProvider = Arc<dyn Fn(&str) -> Result<Token, String> + Send + Sync>;

/// How the connector connects, and its bounds.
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
    /// Largest answer of one listing page (bytes).
    pub max_page_bytes: u64,
    /// Most pages of one listing.
    pub max_pages: usize,
    /// Most shares, schemas or tables of one listing.
    pub max_items: usize,
    /// Largest answer of a table's metadata or query (bytes).
    pub max_answer_bytes: u64,
    /// Longest line and most files of a table's answer.
    pub answer: AnswerCaps,
    /// Largest Parquet file read (bytes).
    pub max_file_bytes: u64,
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
            max_items: 100_000,
            max_answer_bytes: 256 << 20,
            answer: AnswerCaps::default(),
            max_file_bytes: 1 << 30,
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_DELTA_SHARING_CA_FILE` (a PEM file of CA certificates),
    /// `_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and `_ENCRYPT` (`0`/`false`: plain HTTP allowed)
    /// applied.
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

/// A sharing server: its URL without a trailing `/`, the prefix every request path follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// `https` (else `http`).
    pub tls: bool,
    /// `scheme://authority/path`, as written but for the scheme and host in lower case and no
    /// trailing `/`.
    pub base: String,
}

/// Longest server URL read, in bytes.
const MAX_HOST: usize = 2048;

fn bad_host(text: &str) -> String {
    format!(
        "`{}` is not a Delta Sharing server URL (the endpoint of the provider's profile file, \
         https://<host>/<prefix>)",
        text.trim().chars().take(80).collect::<String>()
    )
}

/// Reads the `host` argument: an `http(s)://` URL with a host and an optional path prefix, no user
/// info, query string or fragment.
pub fn server(text: &str) -> Result<Server, String> {
    let t = text.trim();
    if t.len() > MAX_HOST || t.chars().any(|c| c.is_control() || c == ' ') {
        return Err(bad_host(text));
    }
    let lower = t.to_ascii_lowercase();
    let (tls, rest) = if lower.starts_with("https://") {
        (true, t.get(8..).unwrap_or(""))
    } else if lower.starts_with("http://") {
        (false, t.get(7..).unwrap_or(""))
    } else {
        return Err(bad_host(text));
    };
    if rest.contains(['?', '#']) {
        return Err(format!(
            "{}: a URL with a query string is not read",
            bad_host(text)
        ));
    }
    let (authority, path) = match rest.find('/') {
        Some(i) => (rest.get(..i).unwrap_or(rest), rest.get(i..).unwrap_or("")),
        None => (rest, ""),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err(bad_host(text));
    }
    bicraft_data::wire::host_port(authority, PRODUCT_NAME, if tls { 443 } else { 80 })?;
    let path = path.trim_end_matches('/');
    if path
        .split('/')
        .skip(1)
        .any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err(bad_host(text));
    }
    Ok(Server {
        tls,
        base: format!(
            "{}://{}{path}",
            if tls { "https" } else { "http" },
            authority.to_ascii_lowercase()
        ),
    })
}

const PRODUCT_NAME: &str = "Delta Sharing";

/// The name tokens and privacy levels key a server by: its URL as [`server`] reads it, else the
/// text in lower case.
pub fn key(host: &str) -> String {
    match server(host) {
        Ok(s) => s.base,
        Err(_) => host.trim().to_ascii_lowercase(),
    }
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// The arguments of `DeltaSharing.Contents(host, options?)`: the server's URL and the row
/// limit (`options[rowLimitHint]`, else [`DEFAULT_ROW_LIMIT`]).
fn arguments(args: &[Arg]) -> Result<(&str, u64), ConnectError> {
    if args.is_empty() || args.len() > 2 {
        return Err(unsupported(format!(
            "{FUNCTION} takes the sharing server's URL and an options record"
        )));
    }
    let host = match args.first() {
        Some(Arg::Text(t)) if !t.trim().is_empty() => t.as_str(),
        _ => return Err(unsupported(format!("{FUNCTION}: the host must be a URL (text)"))),
    };
    let mut row_limit = DEFAULT_ROW_LIMIT;
    match args.get(1) {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            for (name, v) in fields {
                let shown = name.chars().take(64).collect::<String>();
                match (name.as_str(), v) {
                    (_, Arg::Null) => {}
                    ("rowLimitHint", Arg::Number(n))
                        if n.fract() == 0.0 && (1.0..=f64::from(i32::MAX)).contains(n) =>
                    {
                        // a whole number of 1 to 2^31 - 1, so the conversion is exact
                        row_limit = *n as u64;
                    }
                    ("rowLimitHint", _) => {
                        return Err(unsupported(format!(
                            "{FUNCTION}: rowLimitHint must be a whole number of rows from 1 to {}",
                            i32::MAX
                        )));
                    }
                    ("predicateHints" | "jsonPredicateHints", _) => {
                        return Err(unsupported(format!(
                            "{FUNCTION}: the option `{shown}` is not supported by BIcraft: it sends no predicate hints \
                             and filters a table's rows itself"
                        )));
                    }
                    (
                        "startingVersion"
                        | "endingVersion"
                        | "startingTimestamp"
                        | "endingTimestamp"
                        | "readChangeFeed"
                        | "includeHistoricalMetadata",
                        _,
                    ) => {
                        return Err(unsupported(format!(
                            "{FUNCTION}: the option `{shown}` asks for a table's change data feed, which BIcraft \
                             does not read"
                        )));
                    }
                    _ => {
                        return Err(unsupported(format!(
                            "{FUNCTION}: the option `{shown}` is not supported by BIcraft (Microsoft Learn documents \
                             rowLimitHint only)"
                        )));
                    }
                }
            }
        }
        Some(_) => return Err(unsupported(format!("{FUNCTION}: the options must be a record"))),
    }
    Ok((host, row_limit))
}

/// The connector.
pub struct DeltaSharingConnector {
    credentials: CredentialProvider,
    settings: Settings,
}

impl std::fmt::Debug for DeltaSharingConnector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DeltaSharingConnector(..)")
    }
}

impl DeltaSharingConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
        }
    }
}

impl Connector for DeltaSharingConnector {
    fn name(&self) -> &'static str {
        "deltasharing"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if function != FUNCTION {
            return Err(unsupported(format!(
                "`{function}` is not a Delta Sharing function"
            )));
        }
        let (host, row_limit) = arguments(args)?;
        let server = server(host).map_err(|m| unsupported(format!("{FUNCTION}: {m}")))?;
        if !server.tls && self.settings.encrypt {
            return Err(unsupported(format!(
                "{FUNCTION}: `{}` is plain HTTP; a Delta Sharing server is reached over HTTPS (set {ENCRYPT_ENV}=0 for \
                 a local server)",
                host.trim().chars().take(80).collect::<String>()
            )));
        }
        let store = table::Store::new(&self.settings, Arc::clone(&self.credentials), server);
        Ok(Box::new(table::Navigator::new(store, row_limit)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_and_keys() {
        let s = server("HTTPS://Sharing.Example.com/api/2.0/delta-sharing/metastores/AbC/").unwrap();
        assert_eq!(
            s.base,
            "https://sharing.example.com/api/2.0/delta-sharing/metastores/AbC"
        );
        assert!(s.tls);
        assert_eq!(
            key("https://sharing.example.com/x/"),
            key("https://SHARING.example.com/x")
        );
        assert_eq!(
            server("http://127.0.0.1:8080").unwrap().base,
            "http://127.0.0.1:8080"
        );
        for bad in [
            "",
            "sharing.example.com",
            "ftp://h/x",
            "https://user@h/x",
            "https://h/x?y=1",
            "https:///x",
            "https://h/a//b",
            "https://h/../b",
        ] {
            assert!(server(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn checked_arguments() {
        let host = Arg::Text("https://h/p".into());
        let rec = |f: Vec<(&str, Arg)>| Arg::Record(f.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
        assert_eq!(
            arguments(std::slice::from_ref(&host)).unwrap().1,
            DEFAULT_ROW_LIMIT
        );
        assert_eq!(
            arguments(&[host.clone(), rec(vec![("rowLimitHint", Arg::Number(25.0))])])
                .unwrap()
                .1,
            25
        );
        for bad in [
            vec![],
            vec![Arg::Null],
            vec![host.clone(), Arg::Number(1.0)],
            vec![host.clone(), rec(vec![("rowLimitHint", Arg::Number(0.5))])],
            vec![host.clone(), rec(vec![("rowLimitHint", Arg::Number(-1.0))])],
            vec![host.clone(), rec(vec![("predicateHints", Arg::List(vec![]))])],
            vec![host.clone(), rec(vec![("startingVersion", Arg::Number(1.0))])],
            vec![host.clone(), rec(vec![("other", Arg::Number(1.0))])],
            vec![host.clone(), Arg::Null, Arg::Null],
        ] {
            assert!(arguments(&bad).is_err(), "{bad:?}");
        }
        let e = arguments(&[host, rec(vec![("predicateHints", Arg::List(vec![]))])]).unwrap_err();
        assert!(e.message.contains("predicate hints"), "{e}");
    }

    #[test]
    fn tokens_are_masked() {
        let t = Token::new(" dapi-secret-token ").unwrap();
        assert_eq!(format!("{t:?}"), "Token(..)");
        assert_eq!(t.scrub("bad dapi-secret-token here"), "bad *** here");
        assert!(Token::new("").is_none());
        assert!(Token::new("a\nb").is_none());
    }
}
