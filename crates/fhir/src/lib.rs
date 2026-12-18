//! L3: the FHIR connector of BIcraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["fhir"]`), it runs `Fhir.Contents(url, searchQuery)`, the
//! function of Power Query's FHIR connector (Microsoft Learn, *FHIR*: `url` the FHIR server's
//! base URL, `searchQuery` an optional search such as `Patient?address-postalcode=98052`), over
//! the RESTful API of HL7 FHIR R4 (hl7.org/fhir/R4: `http.html`, `search.html`, `bundle.html`,
//! `capabilitystatement.html`, `json.html`):
//!
//! - a navigation table of the resource types the server's CapabilityStatement (`GET
//!   [base]/metadata`) says it searches, navigated by `Name` (Learn's `{[Name = "Patient"]}[Data]`),
//!   or, with a `searchQuery`, of its resource type alone ([`table`]);
//! - a resource type's table: every page of the search `GET [base]/<Type>?<parameters>`, followed
//!   through each Bundle's `next` link (on the server's base only), each resource one row, its
//!   top-level elements as columns (in the order they first appear), nested elements as records,
//!   lists and, for arrays of elements, nested tables ([`bundle`]), and the `<referenceId>` column
//!   Learn's *FHIR relationships* describes (`<resourceType>/<id>`); when the server serves the
//!   type's StructureDefinition, its elements are the columns, typed ([`schema`]), and filters on
//!   them fold into the search parameters the server declares ([`fold`], Learn's *FHIR query
//!   folding*); a row limit stops the paging.
//!
//! Sign-in ([`Credential`]): anonymous, or an organizational account's bearer token, the two
//! kinds Learn lists, asked of the caller ([`CredentialProvider`]) by the server's [`key`]; a
//! token never appears in an error. Every exchange is bounded in time, bytes, pages, resources,
//! columns and nesting. No real FHIR server has been reached yet: the client is implemented from
//! the public specification and tested against the fake server of [`fake`]. See
//! `docs/formats/fhir.md`.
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

pub mod bundle;
mod client;
pub mod fold;
pub mod schema;
mod table;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{Arg, ConnectError, ConnectErrorKind, Connector, Source};

pub use bundle::{Page, read_bundle, read_outcome, read_types, rows};

/// The M function this connector runs.
pub const FUNCTION: &str = "Fhir.Contents";

/// The environment variables [`Settings::from_env`] reads.
pub const CA_FILE_ENV: &str = "BICRAFT_FHIR_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_FHIR_TRUST_SERVER_CERTIFICATE";
pub const ENCRYPT_ENV: &str = "BICRAFT_FHIR_ENCRYPT";

/// Longest bearer token read, in bytes.
pub const MAX_TOKEN: usize = 16 << 10;
/// Longest server URL read, in bytes.
const MAX_URL: usize = 2048;
/// Longest search query read, in bytes.
pub const MAX_SEARCH: usize = 4096;

/// A bearer token; shown nowhere.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(..)")
    }
}

impl Token {
    /// A token of 1 to [`MAX_TOKEN`] bytes without spaces or control characters.
    pub fn new(text: &str) -> Option<Self> {
        let t = text.trim();
        (!t.is_empty() && t.len() <= MAX_TOKEN && !t.chars().any(|c| c.is_control() || c == ' '))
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

/// How a server is signed in to: Learn's *Anonymous*, or *Organizational account* (a Microsoft
/// Entra ID access token whose audience is the server, sent as `Authorization: Bearer`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Credential {
    Anonymous,
    Bearer(Token),
}

/// Where a server's sign-in comes from, asked with the server's [`key`] when the first request
/// runs (`Err`: why there is none, shown to the user).
pub type CredentialProvider = Arc<dyn Fn(&str) -> Result<Credential, String> + Send + Sync>;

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
    /// Largest answer of one request (bytes).
    pub max_page_bytes: u64,
    /// Most pages of one search.
    pub max_pages: usize,
    /// Most resources of one search, and most resource types of a CapabilityStatement.
    pub max_resources: usize,
    /// The `_count` asked of each page when the search sets none (`None`: the server's own page
    /// size).
    pub page_size: Option<u32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            request_timeout: Duration::from_secs(5 * 60),
            encrypt: true,
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            max_page_bytes: 64 << 20,
            max_pages: 10_000,
            max_resources: 1_000_000,
            page_size: Some(1000),
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_FHIR_CA_FILE` (a PEM file of CA certificates),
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

/// A FHIR server: its base URL without a trailing `/`, the prefix every request path follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// `https` (else `http`).
    pub tls: bool,
    /// `scheme://authority`, in lower case.
    pub origin: String,
    /// The path prefix as written, without a trailing `/` (empty for the root).
    pub path: String,
}

impl Server {
    /// `scheme://authority/path`.
    pub fn base(&self) -> String {
        format!("{}{}", self.origin, self.path)
    }
}

fn bad_url(text: &str) -> String {
    format!(
        "`{}` is not a FHIR server URL (https://<host>[/<path>], the server's base URL)",
        text.trim().chars().take(80).collect::<String>()
    )
}

/// Splits an `http(s)://` URL into its scheme (true for https), authority and path, refusing
/// user info, an empty host, spaces and control characters. The query stays on the path.
fn split_url(t: &str) -> Option<(bool, &str, &str)> {
    if t.chars().any(|c| c.is_control() || c == ' ') {
        return None;
    }
    let lower = t.get(..8).unwrap_or(t).to_ascii_lowercase();
    let (tls, rest) = if lower.starts_with("https://") {
        (true, t.get(8..)?)
    } else if lower.starts_with("http://") {
        (false, t.get(7..)?)
    } else {
        return None;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest.get(..end)?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Some((tls, authority, rest.get(end..)?))
}

/// Reads the `url` argument: an `http(s)://` URL with a host and an optional path, no user info,
/// query string or fragment.
pub fn server(text: &str) -> Result<Server, String> {
    let t = text.trim();
    if t.len() > MAX_URL {
        return Err(bad_url(text));
    }
    let (tls, authority, path) = split_url(t).ok_or_else(|| bad_url(text))?;
    if path.contains(['?', '#']) {
        return Err(format!(
            "{}: a URL with a query string is not read",
            bad_url(text)
        ));
    }
    bicraft_data::wire::host_port(authority, "FHIR", if tls { 443 } else { 80 })?;
    let path = path.trim_end_matches('/');
    if path
        .split('/')
        .skip(1)
        .any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err(bad_url(text));
    }
    Ok(Server {
        tls,
        origin: format!(
            "{}://{}",
            if tls { "https" } else { "http" },
            authority.to_ascii_lowercase()
        ),
        path: path.to_string(),
    })
}

/// The name credentials and privacy levels key a server by: its base URL as [`server`] reads
/// it, else the text in lower case.
pub fn key(url: &str) -> String {
    match server(url) {
        Ok(s) => s.base(),
        Err(_) => url.trim().to_ascii_lowercase(),
    }
}

/// A search, `searchQuery` read: the resource type it searches and its parameters as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    pub resource_type: String,
    /// The query string after `?`, sent as written (empty: every resource of the type).
    pub parameters: String,
}

/// Whether `t` may name a resource type: an upper-case ASCII letter, then letters and digits.
pub fn is_type_name(t: &str) -> bool {
    let mut c = t.chars();
    c.next().is_some_and(|f| f.is_ascii_uppercase()) && t.len() <= 64 && c.all(|x| x.is_ascii_alphanumeric())
}

/// Reads `searchQuery`, Learn's *Query*: `<Type>[?<parameters>]` relative to the server's base
/// (`Patient?address-postalcode=98052`), at most [`MAX_SEARCH`] bytes, with no scheme, host,
/// absolute path, fragment, space or control character.
pub fn search_query(text: &str) -> Result<Search, String> {
    let t = text.trim();
    let shown = t.chars().take(80).collect::<String>();
    if t.len() > MAX_SEARCH {
        return Err(format!("the search query is longer than {MAX_SEARCH} bytes"));
    }
    if t.contains("://") || t.starts_with('/') || t.starts_with('\\') {
        return Err(format!(
            "the search query `{shown}` names a server or a path: write it relative to the server's URL, as \
             <ResourceType>?<parameters> (Patient?gender=female)"
        ));
    }
    if t.chars().any(|c| c.is_control() || c.is_whitespace() || c == '#') {
        return Err(format!(
            "the search query `{shown}` holds a space, a control character or a fragment (#); percent-encode them"
        ));
    }
    let (ty, parameters) = t.split_once('?').unwrap_or((t, ""));
    if !is_type_name(ty) {
        return Err(format!(
            "the search query `{shown}` does not start with a resource type: write <ResourceType>?<parameters> \
             (Patient?gender=female)"
        ));
    }
    Ok(Search {
        resource_type: ty.to_string(),
        parameters: parameters.trim_start_matches('&').to_string(),
    })
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// The arguments of `Fhir.Contents(url, searchQuery)`: the server's URL and the search, when
/// one is given (null or empty: none).
fn arguments(args: &[Arg]) -> Result<(&str, Option<Search>), ConnectError> {
    if args.is_empty() || args.len() > 2 {
        return Err(unsupported(format!(
            "{FUNCTION} takes the FHIR server's URL and a search query (text or null)"
        )));
    }
    let url = match args.first() {
        Some(Arg::Text(t)) if !t.trim().is_empty() => t.as_str(),
        _ => return Err(unsupported(format!("{FUNCTION}: the url must be a URL (text)"))),
    };
    let search = match args.get(1) {
        None | Some(Arg::Null) => None,
        Some(Arg::Text(t)) if t.trim().is_empty() => None,
        Some(Arg::Text(t)) => Some(search_query(t).map_err(|m| unsupported(format!("{FUNCTION}: {m}")))?),
        Some(_) => {
            return Err(unsupported(format!(
                "{FUNCTION}: the search query must be text or null"
            )));
        }
    };
    Ok((url, search))
}

/// The connector.
pub struct FhirConnector {
    credentials: CredentialProvider,
    settings: Settings,
}

impl std::fmt::Debug for FhirConnector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FhirConnector(..)")
    }
}

impl FhirConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
        }
    }
}

impl Connector for FhirConnector {
    fn name(&self) -> &'static str {
        "fhir"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if function != FUNCTION {
            return Err(unsupported(format!("`{function}` is not a FHIR function")));
        }
        let (url, search) = arguments(args)?;
        let server = server(url).map_err(|m| unsupported(format!("{FUNCTION}: {m}")))?;
        if !server.tls && self.settings.encrypt {
            return Err(unsupported(format!(
                "{FUNCTION}: `{}` is plain HTTP; a FHIR server is reached over HTTPS (set {ENCRYPT_ENV}=0 for a \
                 local server)",
                url.trim().chars().take(80).collect::<String>()
            )));
        }
        let store = table::Store::new(&self.settings, Arc::clone(&self.credentials), server);
        Ok(Box::new(table::Navigator::new(store, search)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_and_keys() {
        let s = server("HTTPS://Fhir.Example.com/R4/").unwrap();
        assert_eq!(s.base(), "https://fhir.example.com/R4");
        assert!(s.tls);
        assert_eq!(
            key("https://fhir.example.com/R4/"),
            key("https://FHIR.example.com/R4")
        );
        assert_eq!(
            server("http://127.0.0.1:8080").unwrap().base(),
            "http://127.0.0.1:8080"
        );
        for bad in [
            "",
            "fhir.example.com",
            "ftp://h/x",
            "https://user@h/x",
            "https://h/x?y=1",
            "https://h/x#f",
            "https:///x",
            "https://h/a//b",
            "https://h/../b",
        ] {
            assert!(server(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn search_queries_are_relative_and_bounded() {
        assert_eq!(
            search_query(" Patient?address-postalcode=98052 ").unwrap(),
            Search {
                resource_type: "Patient".into(),
                parameters: "address-postalcode=98052".into()
            }
        );
        assert_eq!(search_query("Observation").unwrap().parameters, "");
        let long = format!("Patient?name={}", "a".repeat(MAX_SEARCH));
        for bad in [
            "https://evil.example/Patient?x=1",
            "//evil.example/Patient",
            "/Patient?x=1",
            "patient?x=1",
            "?gender=female",
            "Patient?name=a b",
            "Patient?x=1#frag",
            "Patient?x=\u{1}1",
            "Pat/ient",
            long.as_str(),
        ] {
            assert!(search_query(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn checked_arguments() {
        let url = Arg::Text("https://h/r4".into());
        assert!(arguments(std::slice::from_ref(&url)).unwrap().1.is_none());
        assert!(arguments(&[url.clone(), Arg::Null]).unwrap().1.is_none());
        assert_eq!(
            arguments(&[url.clone(), Arg::Text("Patient?gender=female".into())])
                .unwrap()
                .1
                .map(|s| s.resource_type),
            Some("Patient".into())
        );
        for bad in [
            vec![],
            vec![Arg::Null],
            vec![url.clone(), Arg::Number(1.0)],
            vec![url.clone(), Arg::Text("http://other/Patient".into())],
            vec![url.clone(), Arg::Null, Arg::Null],
        ] {
            assert!(arguments(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn tokens_are_masked() {
        let t = Token::new(" eyJ0eXAiOiJKV1Qi.secret ").unwrap();
        assert_eq!(format!("{t:?}"), "Token(..)");
        assert_eq!(
            format!("{:?}", Credential::Bearer(t.clone())),
            "Bearer(Token(..))"
        );
        assert_eq!(t.scrub("bad eyJ0eXAiOiJKV1Qi.secret here"), "bad *** here");
        assert!(Token::new("").is_none());
        assert!(Token::new("a\nb").is_none());
    }
}
