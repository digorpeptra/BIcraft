//! The HTTP side of both connectors: URLs (relative paths, query strings), one bounded request
//! through `ureq` (blocking, rustls), and the response cache of one connector.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};
use bicraft_data::retry::Throttle;
use bicraft_env::authority::SELF_SIGNED;

use crate::Settings;
use crate::auth::{self, Credential, Lookup, Secret};

/// Longest URL a request takes, in bytes.
pub const MAX_URL: usize = 64 * 1024;
/// Most headers a request takes.
const MAX_HEADERS: usize = 64;
/// Most bytes one connector keeps in its response cache.
const MAX_CACHED: usize = 64 << 20;

pub(crate) fn net(m: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, m)
}

pub(crate) fn unsupported(m: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, m)
}

pub(crate) fn source(m: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::DataSource, m)
}

/// Whether a byte is kept as is in a query component (RFC 3986 unreserved characters and the
/// sub-delimiters OData writes in its options: `,` `'` `(` `)` `:` `$` `/`).
fn kept(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'-' | b'.' | b'_' | b'~' | b',' | b'\'' | b'(' | b')' | b':' | b'$' | b'/'
        )
}

/// `text` percent-encoded for a query name or value (UTF-8, space as `%20`).
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if kept(b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A percent-encoded URL component decoded (invalid UTF-8 replaced, a stray `%` kept).
pub fn decode_component(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        let hex = |j: usize| b.get(j).and_then(|x| char::from(*x).to_digit(16));
        match (c, hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
                i += 3;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `text` percent-encoded for a path segment (`/` kept: a relative path may hold several).
fn encode_path(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'/'
                    | b'('
                    | b')'
                    | b'\''
                    | b','
                    | b':'
                    | b'@'
                    | b'='
                    | b'%'
                    | b'$'
            )
        {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `url` as it is sent: spaces, characters outside ASCII and the few ASCII ones no URL holds
/// percent-encoded (UTF-8), as a browser does; what is encoded already stays.
pub fn escape(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for c in url.trim().chars() {
        if c == ' ' || !c.is_ascii() || matches!(c, '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}') {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `url` for a message: clipped, and without what stands before an `@` in its host part (a user
/// name and a password).
fn shown(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return clip(url);
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, tail) = rest.split_at(end);
    match host.rsplit_once('@') {
        Some((_, host)) => clip(&format!("{scheme}://…@{host}{tail}")),
        None => clip(url),
    }
}

/// A checked absolute `http`/`https` URL.
pub fn check_url(url: &str) -> Result<(), ConnectError> {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(unsupported(format!(
            "`{}` is not an http or https URL",
            shown(url)
        )));
    }
    if url.len() > MAX_URL {
        return Err(unsupported(format!("the URL is longer than {MAX_URL} bytes")));
    }
    if url.chars().any(|c| c.is_control() || c == ' ') {
        return Err(unsupported(format!(
            "the URL `{}` holds a space or a control character",
            shown(url)
        )));
    }
    let rest = url.split_once("://").map_or("", |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.contains('@') {
        return Err(unsupported(format!(
            "the URL `{}` names no host (or holds a user name)",
            shown(url)
        )));
    }
    Ok(())
}

/// The start of a long text, for messages.
pub fn clip(t: &str) -> String {
    match t.char_indices().nth(200) {
        Some((i, _)) => format!("{}…", t.get(..i).unwrap_or(t)),
        None => t.to_string(),
    }
}

/// Leaves out the headers that sign a request in, which only the origin they were written for gets.
pub(crate) fn leave_credentials(headers: &mut Vec<(String, String)>) {
    headers.retain(|(n, _)| !n.eq_ignore_ascii_case("authorization") && !n.eq_ignore_ascii_case("cookie"));
}

/// `scheme://host[:port]` of a URL (lower case), to keep links on the feed's origin.
pub fn origin(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    format!("{}://{}", scheme.to_ascii_lowercase(), host.to_ascii_lowercase())
}

/// `url` when it is on the origin of the feed or site `home`, written with that origin; `None`:
/// another host or port. A default port may be written or not, and between two URLs on their
/// schemes' default ports the scheme may differ: a service behind a proxy that ends TLS writes
/// `http://` links to itself. The scheme used is always `home`'s.
pub fn on_origin(url: &str, home: &str) -> Option<String> {
    let parts = |u: &str| {
        let (scheme, host) = origin(u)
            .split_once("://")
            .map(|(s, h)| (s.to_string(), h.to_string()))?;
        let port = match scheme.as_str() {
            "https" => ":443",
            _ => ":80",
        };
        let bare = host.strip_suffix(port).unwrap_or(&host).to_string();
        // an address in brackets holds `:` itself
        let named = bare.rsplit(']').next().unwrap_or(&bare).contains(':');
        Some((scheme, bare, named))
    };
    let ((s1, h1, port), (s2, h2, _)) = (parts(url)?, parts(home)?);
    if h1 != h2 || (s1 != s2 && port) {
        return None;
    }
    let rest = url.get(origin_as_written(url).len()..)?;
    Some(format!("{}{rest}", origin_as_written(home)))
}

/// `base` with `relative` appended as a path (one `/` between them), before its query.
pub fn join_path(base: &str, relative: &str) -> String {
    let (path, query) = match base.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (base, None),
    };
    let rel = relative.trim_start_matches('/');
    let mut out = path.to_string();
    if !rel.is_empty() {
        if !out.ends_with('/') {
            out.push('/');
        }
        out.push_str(&encode_path(rel));
    }
    if let Some(q) = query {
        out.push('?');
        out.push_str(q);
    }
    out
}

/// `url` without the pairs of its query named `name`.
fn without_pair(url: &str, name: &str) -> String {
    let Some((path, query)) = url.split_once('?') else {
        return url.to_string();
    };
    let named = |pair: &&str| decode_component(pair.split('=').next().unwrap_or(pair)) == name;
    let kept: Vec<&str> = query.split('&').filter(|p| !named(p)).collect();
    if kept.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", kept.join("&"))
    }
}

/// `url` with `pairs` appended to its query string (encoded).
pub fn with_query(url: &str, pairs: &[(String, String)]) -> String {
    if pairs.is_empty() {
        return url.to_string();
    }
    // a fragment is never sent
    let url = url.split('#').next().unwrap_or(url);
    let mut out = url.to_string();
    let mut sep = if url.contains('?') {
        if url.ends_with('?') || url.ends_with('&') {
            ""
        } else {
            "&"
        }
    } else {
        "?"
    };
    for (k, v) in pairs {
        out.push_str(sep);
        out.push_str(&encode(k));
        out.push('=');
        out.push_str(&encode(v));
        sep = "&";
    }
    out
}

/// One request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Request {
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// A body: the request is a POST.
    pub body: Option<Vec<u8>>,
    pub timeout: Option<Duration>,
    /// `Web.Contents`'s `ApiKeyName`: the query parameter a Web API key credential is sent in.
    pub api_key_name: Option<String>,
}

/// What came back.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub reason: String,
    pub content_type: String,
    pub body: Arc<Vec<u8>>,
    /// The wait a `Retry-After` header names in whole seconds (a throttled answer), if any.
    pub retry_after: Option<Duration>,
    /// The URL that answered: the request's own, or the last one it was redirected to.
    pub url: String,
    /// The headers of [`SHOWN`] the answer had, in its order.
    pub headers: Vec<(String, String)>,
}

/// The response headers given with a body (Microsoft Learn, *Web.Contents*: outside a custom
/// connector only a subset is, for security): those Learn's *Web.Headers* page shows.
const SHOWN: &[&str] = &[
    "Cache-Control",
    "Content-Encoding",
    "Content-Length",
    "Content-Type",
    "Date",
    "Expires",
    "Vary",
];

/// The statuses `Web.Contents` sends a request again for (Microsoft Learn, *Handle status codes
/// by using Web.Contents*).
fn transient(status: u16) -> bool {
    matches!(status, 408 | 429 | 503 | 504 | 509)
}

/// The shortest wait before a request is sent again (Learn, same page).
const MIN_WAIT: Duration = Duration::from_millis(500);

/// How one request is sent, beside what it says ([`Client::send_with`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct Handling<'a> {
    /// The cache is not read.
    pub fresh: bool,
    /// Statuses the caller handles itself: neither followed nor sent again.
    pub manual: &'a [u16],
    /// Headers (names in any case) the cache does not tell requests apart by.
    pub uncached: &'a [String],
}

/// A body sent in `encoding` (a `Content-Encoding`), at most `limit` bytes once read.
fn decoded(body: Vec<u8>, encoding: &str, limit: u64, url: &str) -> Result<Vec<u8>, ConnectError> {
    let encoding = encoding.trim().to_ascii_lowercase();
    if body.is_empty() || encoding.is_empty() || encoding == "identity" {
        return Ok(body);
    }
    let raw = body.as_slice();
    let mut reader: Box<dyn Read + '_> = match encoding.as_str() {
        "gzip" | "x-gzip" => Box::new(flate2::read::MultiGzDecoder::new(raw)),
        // zlib as RFC 9110 says, or the bare stream some servers send
        "deflate" => match raw {
            [a, b, ..] if a & 0x0F == 8 && (u16::from(*a) * 256 + u16::from(*b)) % 31 == 0 => {
                Box::new(flate2::read::ZlibDecoder::new(raw))
            }
            _ => Box::new(flate2::read::DeflateDecoder::new(raw)),
        },
        other => {
            return Err(net(format!(
                "{} answered in the encoding `{}`, which was not asked for",
                clip(url),
                clip(other)
            )));
        }
    };
    let mut out = Vec::new();
    reader
        .by_ref()
        .take(limit.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|e| {
            net(format!(
                "the {encoding} response of {} is damaged: {e}",
                clip(url)
            ))
        })?;
    if u64::try_from(out.len()).unwrap_or(u64::MAX) > limit {
        return Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!("the response of {} is larger than {limit} bytes", clip(url)),
        ));
    }
    Ok(out)
}

/// The wait of a `Retry-After` value in whole seconds (its HTTP-date form is not read).
pub fn retry_after(value: &str) -> Option<Duration> {
    let v = value.trim();
    if v.is_empty() || v.len() > 10 || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse::<u64>().ok().map(Duration::from_secs)
}

/// Header names the client manages itself.
fn managed(name: &str) -> bool {
    [
        "host",
        "content-length",
        "transfer-encoding",
        "connection",
        "upgrade",
        "te",
        "trailer",
    ]
    .iter()
    .any(|m| name.eq_ignore_ascii_case(m))
}

/// Checks headers given in M (`Headers = [...]`).
pub fn check_headers(headers: &[(String, String)]) -> Result<(), ConnectError> {
    if headers.len() > MAX_HEADERS {
        return Err(unsupported(format!("more than {MAX_HEADERS} headers")));
    }
    for (n, v) in headers {
        let token = !n.is_empty()
            && n.len() <= 256
            && n.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        if !token {
            return Err(unsupported(format!("`{}` is not a header name", clip(n))));
        }
        if managed(n) {
            return Err(unsupported(format!("the header `{n}` cannot be set")));
        }
        if v.len() > 16 * 1024 || v.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
            return Err(unsupported(format!("the value of the header `{n}` is not valid")));
        }
    }
    Ok(())
}

/// The HTTP client of one connector, with its response cache (successful GETs and POSTs, by
/// request, up to [`MAX_CACHED`] bytes), so a query that reads a URL twice sends one request.
///
/// Redirects are followed here, not by `ureq`: each hop's credential is looked up for its own
/// URL ([`Lookup`]), so a credential never follows a redirect to another source, and a header
/// the query set itself named `Authorization` or `Cookie` is dropped when the origin changes.
pub struct Client {
    agent: ureq::Agent,
    /// The client that trusts [`Settings::extra_roots`], when there are some.
    private: Option<ureq::Agent>,
    /// The origins whose certificate one of those authorities signed, asked through `private` first.
    signed_privately: Mutex<HashSet<String>>,
    settings: Settings,
    credentials: Option<Lookup>,
    cache: Mutex<(HashMap<Request, Response>, usize)>,
}

/// Whether a status is a redirect with a `Location`.
fn redirect(status: u16) -> bool {
    matches!(status, 300 | 301 | 302 | 303 | 307 | 308)
}

/// A path without its `.` and `..` segments (RFC 3986, 5.2.4).
fn without_dots(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut parts = path.split('/').peekable();
    while let Some(p) = parts.next() {
        let last = parts.peek().is_none();
        match p {
            "." | ".." => {
                // the first, empty part stands for the leading `/`
                if p == ".." && out.len() > 1 {
                    out.pop();
                }
                if last {
                    out.push("");
                }
            }
            _ => out.push(p),
        }
    }
    out.join("/")
}

/// `location` resolved against `url` (RFC 3986, 5.2: absolute, relative to the origin, to the
/// path or to the query).
pub fn resolve(url: &str, location: &str) -> String {
    let l = location.trim();
    let lower = l.get(..8).unwrap_or(l).to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return l.to_string();
    }
    if let Some(rest) = l.strip_prefix("//") {
        let scheme = url.split("://").next().unwrap_or("https");
        return format!("{scheme}://{rest}");
    }
    let path = url.split(['?', '#']).next().unwrap_or(url);
    if l.is_empty() || l.starts_with('?') || l.starts_with('#') {
        return format!("{path}{l}");
    }
    let (to, rest) = l.split_at(l.find(['?', '#']).unwrap_or(l.len()));
    let from = origin_as_written(url);
    let folder = path
        .get(from.len()..)
        .and_then(|p| p.rfind('/').and_then(|i| p.get(..=i)))
        .filter(|_| !to.starts_with('/'))
        .unwrap_or(if to.starts_with('/') { "" } else { "/" });
    format!("{from}{}{rest}", without_dots(&format!("{folder}{to}")))
}

/// `scheme://host[:port]` of a URL as written.
fn origin_as_written(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    format!("{scheme}://{host}")
}

/// Whether the server's certificate was refused because no trusted authority signed it (rustls's
/// `CertificateError::UnknownIssuer`, or `BadSignature` when one of the same name has another key,
/// which ureq hands over in an I/O error; or because the server signed it itself).
fn unknown_authority(e: &ureq::Error) -> bool {
    let e = e.to_string();
    e.contains("UnknownIssuer") || e.contains("BadSignature") || e.contains(SELF_SIGNED)
}

/// A request as it is sent.
struct Message<'a> {
    url: &'a str,
    headers: &'a [(String, String)],
    body: Option<&'a [u8]>,
    timeout: Option<Duration>,
}

type Answer = ureq::http::Response<ureq::Body>;

impl Message<'_> {
    /// `signed`: the value of `Authorization`.
    fn send(&self, agent: &ureq::Agent, signed: Option<&str>) -> Result<Answer, ureq::Error> {
        let own = signed.map(|v| ("Authorization", v));
        let headers = self.headers.iter().map(|(n, v)| (n.as_str(), v.as_str()));
        let headers = headers.filter(|(n, _)| signed.is_none() || !n.eq_ignore_ascii_case("authorization"));
        macro_rules! dressed {
            ($b:expr) => {{
                let mut b = $b;
                for (n, v) in headers.chain(own) {
                    b = b.header(n, v);
                }
                if let Some(t) = self.timeout {
                    b = b.config().timeout_global(Some(t)).build();
                }
                b
            }};
        }
        match self.body {
            Some(body) => dressed!(agent.post(self.url)).send(body),
            None => dressed!(agent.get(self.url)).call(),
        }
    }

    /// Sends it as a Windows account ([MS-NTHT]): NTLM's first message, the server's challenge, then the request
    /// itself with the answer, on one connection of its own, as the connection is what is signed in: no other
    /// request goes there. The first message goes with a GET without the body: a server that asks for no
    /// sign-in reads the body once. A refused account is the server's answer, a 401.
    fn by_ntlm(&self, agent: &ureq::Agent, user: &str, password: &Secret) -> Result<Answer, ureq::Error> {
        let agent = bicraft_data::reach::http_agent(agent.config().clone());
        let failed =
            |why: String| ureq::Error::Other(format!("the Windows (NTLM) sign-in failed: {why}").into());
        let uri: Option<ureq::http::Uri> = self.url.parse().ok();
        let host = uri.as_ref().and_then(|u| u.host()).unwrap_or_default();
        let mut ntlm = bicraft_env::authority::Ntlm::start(user, password.expose(), host).map_err(failed)?;
        let first = Message { body: None, ..*self };
        let mut answer = first.send(&agent, Some(&ntlm.header()))?;
        if answer.status() != 401 {
            return match self.body {
                Some(_) => self.send(&agent, None),
                None => Ok(answer),
            };
        }
        let offered = answer.headers().get_all("www-authenticate");
        let offered = bicraft_env::authority::ntlm_offer(offered.iter().filter_map(|v| v.to_str().ok()));
        match offered.as_deref() {
            None => return Err(failed("the server does not offer NTLM".into())),
            Some("") => return Ok(answer),
            Some(challenge) => ntlm.challenged(challenge).map_err(failed)?,
        }
        // read to its end, so that the connection is used again
        let body = answer.body_mut().with_config().limit(MAX_REFUSAL);
        body.read_to_vec()?;
        self.send(&agent, Some(&ntlm.header()))
    }
}

/// Longest page that comes with a server's challenge.
const MAX_REFUSAL: u64 = 1024 * 1024;

impl Client {
    pub fn new(settings: Settings) -> Self {
        Self::with_credentials(settings, None)
    }

    /// A client that sends the credential `credentials` gives each request's URL.
    pub fn with_credentials(settings: Settings, credentials: Option<Lookup>) -> Self {
        let agent = |roots: ureq::tls::RootCerts| {
            bicraft_data::reach::http_agent(
                ureq::Agent::config_builder()
                    .http_status_as_error(false)
                    .max_redirects(0)
                    .proxy(None)
                    .timeout_connect(Some(Duration::from_secs(30)))
                    .timeout_global(Some(settings.timeout))
                    .max_response_header_size(64 * 1024)
                    .tls_config(ureq::tls::TlsConfig::builder().root_certs(roots).build())
                    .user_agent(concat!("bicraft/", env!("CARGO_PKG_VERSION")))
                    .build(),
            )
        };
        let private = (!settings.extra_roots.is_empty()).then(|| {
            let certs: Vec<ureq::tls::Certificate<'static>> = settings
                .extra_roots
                .iter()
                .map(|der| ureq::tls::Certificate::from_der(der).to_owned())
                .collect();
            agent(ureq::tls::RootCerts::new_with_certs(&certs))
        });
        Self {
            agent: agent(ureq::tls::RootCerts::WebPki),
            private,
            signed_privately: Mutex::default(),
            settings,
            credentials,
            cache: Mutex::new((HashMap::new(), 0)),
        }
    }

    /// The credential of `url` (anonymous when none is stored).
    pub(crate) fn credential(&self, url: &str) -> Credential {
        self.credentials
            .as_ref()
            .and_then(|l| l(url))
            .unwrap_or(Credential::Anonymous)
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    fn cached(&self, r: &Request) -> Option<Response> {
        let c = match self.cache.lock() {
            Ok(c) => c,
            Err(p) => p.into_inner(),
        };
        c.0.get(r).cloned()
    }

    fn keep(&self, r: &Request, resp: &Response) {
        let mut c = match self.cache.lock() {
            Ok(c) => c,
            Err(p) => p.into_inner(),
        };
        let size = resp.body.len().saturating_add(r.url.len());
        if c.1.saturating_add(size) <= MAX_CACHED {
            c.1 = c.1.saturating_add(size);
            c.0.insert(r.clone(), resp.clone());
        }
    }

    /// Sends `r` (or answers from the cache unless `fresh`); a body over `max_bytes` (and the
    /// client's own cap) is [`ConnectErrorKind::Limit`]. Any status comes back: the caller
    /// decides what an error is.
    pub fn send(&self, r: &Request, max_bytes: usize, fresh: bool) -> Result<Response, ConnectError> {
        let how = Handling {
            fresh,
            ..Handling::default()
        };
        self.follow(r, r, max_bytes, how)
    }

    /// [`Client::send`] as `how` says, a request the service could not take now (408, 429, 503,
    /// 504, 509) sent again up to [`Settings::web_retry`]'s bounds, after the wait its
    /// `Retry-After` names in seconds, else an exponential backoff.
    pub fn send_with(&self, r: &Request, max_bytes: usize, how: Handling) -> Result<Response, ConnectError> {
        let mut key = r.clone();
        key.headers
            .retain(|(n, _)| !how.uncached.iter().any(|u| u.eq_ignore_ascii_case(n)));
        let mut throttle = Throttle::new(self.settings.web_retry);
        loop {
            let out = self.follow(r, &key, max_bytes, how)?;
            if !transient(out.status) || how.manual.contains(&out.status) {
                return Ok(out);
            }
            let longest = self.settings.web_retry.max_wait;
            let named = out.retry_after.map(|w| w.max(MIN_WAIT).min(longest));
            if !throttle.wait(named) {
                return Ok(out);
            }
        }
    }

    /// One request and its redirects, answered from the cache under `key` or kept there.
    fn follow(
        &self,
        r: &Request,
        key: &Request,
        max_bytes: usize,
        how: Handling,
    ) -> Result<Response, ConnectError> {
        check_url(&r.url)?;
        // an answer a redirect led to is not the one of a query that handles redirects itself
        let followed = |hit: &Response| hit.url != r.url && how.manual.iter().any(|s| redirect(*s));
        if !how.fresh
            && let Some(hit) = self.cached(key).filter(|hit| !followed(hit))
        {
            return Ok(hit);
        }
        let mut hop = r.clone();
        let mut hops = 0u32;
        loop {
            let (status, location, out) = self.send_once(&hop, max_bytes)?;
            match location {
                Some(loc) if redirect(status) && !how.manual.contains(&status) => {
                    hops = hops.saturating_add(1);
                    if hops > self.settings.max_redirects {
                        return Err(net(format!(
                            "{} redirected more than {} times",
                            clip(&r.url),
                            self.settings.max_redirects
                        )));
                    }
                    let next = resolve(&hop.url, &escape(&loc));
                    check_url(&next)?;
                    if origin(&next) != origin(&hop.url) {
                        leave_credentials(&mut hop.headers);
                    }
                    if !matches!(status, 307 | 308) {
                        hop.body = None;
                    }
                    // a key the server repeats is added again where it is stored for
                    hop.url = match &r.api_key_name {
                        Some(name) => without_pair(&next, name),
                        None => next,
                    };
                }
                _ => {
                    if (200..300).contains(&out.status) {
                        self.keep(key, &out);
                    }
                    return Ok(out);
                }
            }
        }
    }

    /// Sends `r` once, without the cache and without following a redirect: its status, its
    /// `Location` and the response (for a caller that checks each hop itself, as WebHDFS's).
    pub fn send_hop(
        &self,
        r: &Request,
        max_bytes: usize,
    ) -> Result<(u16, Option<String>, Response), ConnectError> {
        check_url(&r.url)?;
        self.send_once(r, max_bytes)
    }

    /// Sends a request with the bundled roots, or with the private authorities' when none of those
    /// signed the server's certificate. A server refused so has been sent nothing: the handshake
    /// comes before the request.
    fn over_tls<R>(
        &self,
        url: &str,
        send: impl Fn(&ureq::Agent) -> Result<R, ureq::Error>,
    ) -> Result<R, ureq::Error> {
        let Some(private) = &self.private else {
            return send(&self.agent);
        };
        let known = || {
            self.signed_privately
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        let at = origin(url);
        if known().contains(&at) {
            return send(private);
        }
        match send(&self.agent) {
            Err(e) if unknown_authority(&e) => {
                let sent = send(private)?;
                known().insert(at);
                Ok(sent)
            }
            sent => sent,
        }
    }

    /// One request, without following redirects: its status, `Location` and response.
    fn send_once(
        &self,
        r: &Request,
        max_bytes: usize,
    ) -> Result<(u16, Option<String>, Response), ConnectError> {
        let mut url = r.url.clone();
        let mut headers = r.headers.clone();
        let credential = self.credential(&r.url);
        let mut windows = None;
        if r.api_key_name.is_some() && !matches!(credential, Credential::Key { .. }) {
            return Err(ConnectError::new(
                ConnectErrorKind::Credentials,
                format!(
                    "Web.Contents: `ApiKeyName` needs a Web API key credential for {} (Data source settings, \
                     source.credentials)",
                    clip(&r.url)
                ),
            ));
        }
        match credential {
            Credential::Anonymous => {}
            Credential::Basic { user, password } => {
                headers.push((
                    "Authorization".into(),
                    format!(
                        "Basic {}",
                        auth::base64(format!("{user}:{}", password.expose()).as_bytes())
                    ),
                ));
            }
            Credential::Windows { user, password } => windows = Some((user, password)),
            Credential::Unavailable { reason } => {
                return Err(ConnectError::new(ConnectErrorKind::Credentials, reason));
            }
            Credential::Bearer { token } => {
                headers.push(("Authorization".into(), format!("Bearer {}", token.expose())));
            }
            Credential::Key { key, header } => match (&r.api_key_name, header) {
                (Some(name), _) => url = with_query(&url, &[(name.clone(), key.expose().to_string())]),
                (None, Some(h)) => headers.push((h, key.expose().to_string())),
                (None, None) => {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Credentials,
                        format!(
                            "the Web API key of {} needs the query's ApiKeyName option or a header name \
                             (source.credentials)",
                            clip(&r.url)
                        ),
                    ));
                }
            },
        }
        if !headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("accept-encoding"))
        {
            headers.push(("Accept-Encoding".into(), "gzip, deflate".into()));
        }
        check_headers(&headers)?;
        let limit = u64::try_from(max_bytes)
            .unwrap_or(u64::MAX)
            .min(self.settings.max_response_bytes);
        let message = Message {
            url: &url,
            headers: &headers,
            body: r.body.as_deref(),
            timeout: r.timeout,
        };
        let sent = match &windows {
            None => self.over_tls(&r.url, |agent| message.send(agent, None)),
            Some((user, password)) => self.over_tls(&r.url, |agent| message.by_ntlm(agent, user, password)),
        };
        // the URL may hold a key: messages name the request's own URL
        let resp = sent.map_err(|e| {
            let why = auth::scrub(&e.to_string(), &url);
            let hint = if unknown_authority(&e) {
                format!(" ({} names authorities for web sources only)", crate::CA_FILE_ENV)
            } else {
                String::new()
            };
            net(format!("the request to {} failed: {why}{hint}", clip(&r.url)))
        })?;
        let status = resp.status();
        // some servers write a location in UTF-8 as it is
        let location = resp
            .headers()
            .get("location")
            .and_then(|v| std::str::from_utf8(v.as_bytes()).ok())
            .map(str::to_string);
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let text = |v: &ureq::http::HeaderValue| v.to_str().ok().map(str::to_string);
        let encoding = resp
            .headers()
            .get("content-encoding")
            .and_then(text)
            .unwrap_or_default();
        let shown = resp
            .headers()
            .iter()
            .filter_map(|(n, v)| {
                let name = SHOWN.iter().find(|s| s.eq_ignore_ascii_case(n.as_str()))?;
                Some(((*name).to_string(), text(v)?))
            })
            .collect();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(retry_after);
        let body = resp
            .into_body()
            .into_with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|e| match e {
                ureq::Error::BodyExceedsLimit(n) => ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("the response of {} is larger than {n} bytes", clip(&r.url)),
                ),
                e => net(format!("reading the response of {} failed: {e}", clip(&r.url))),
            })?;
        let body = decoded(body, &encoding, limit, &r.url)?;
        let out = Response {
            status: status.as_u16(),
            reason: status.canonical_reason().unwrap_or("").to_string(),
            content_type,
            body: Arc::new(body),
            retry_after,
            url: r.url.clone(),
            headers: shown,
        };
        Ok((out.status, location, out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(join_path("http://h/api", "v1/x y"), "http://h/api/v1/x%20y");
        assert_eq!(join_path("http://h/api/?a=1", "/v1"), "http://h/api/v1?a=1");
        assert_eq!(
            with_query("http://h/p?a=1", &[("q".into(), "a b&c".into())]),
            "http://h/p?a=1&q=a%20b%26c"
        );
        assert_eq!(
            with_query("http://h/p", &[("$filter".into(), "Id gt 5".into())]),
            "http://h/p?$filter=Id%20gt%205"
        );
        assert!(check_url("ftp://h/x").is_err());
        assert!(check_url("http://user@h/x").is_err());
        // a password in a URL is not repeated
        for url in [
            "http://alice:hunter2@h/x",
            "ftp://alice:hunter2@h",
            "http://alice:hun ter2@h/x",
        ] {
            let e = check_url(url).unwrap_err().message;
            assert!(!e.contains("ter2") && !e.contains("alice"), "{e}");
        }
        assert!(check_url("http:///x").is_err());
        assert!(check_url("https://h.example.com/x?y=1").is_ok());
        assert_eq!(origin("HTTP://H:80/a/b"), "http://h:80");
        assert!(check_headers(&[("Host".into(), "x".into())]).is_err());
        assert!(check_headers(&[("X-A".into(), "a\r\nb".into())]).is_err());
        assert!(check_headers(&[("Accept".into(), "text/csv".into())]).is_ok());
        assert_eq!(resolve("http://h/a/b?x", "c"), "http://h/a/c");
        assert_eq!(resolve("http://h/a/b", "/z"), "http://h/z");
        assert_eq!(resolve("https://h/a", "//k/q"), "https://k/q");
        assert_eq!(resolve("http://h/a", "HTTPS://o/p"), "HTTPS://o/p");
        assert_eq!(resolve("http://h/a/b?x=1", "?x=2"), "http://h/a/b?x=2");
        assert_eq!(resolve("http://h/a/b/c", "../d?u=../e"), "http://h/a/d?u=../e");
        assert_eq!(resolve("http://h/a/b", "./../../.."), "http://h/");
        assert_eq!(resolve("http://h", "c/./d"), "http://h/c/d");
        assert_eq!(resolve("http://h/a/b", "/c/../d/?q"), "http://h/d/?q");
        let on = |u: &str, home: &str| on_origin(u, home);
        assert_eq!(
            on("HTTP://H/a?x", "https://h/f").as_deref(),
            Some("https://h/a?x")
        );
        assert_eq!(
            on("https://h:443/a", "https://h/f").as_deref(),
            Some("https://h/a")
        );
        assert_eq!(
            on("http://[::1]:8080/a", "http://[::1]:8080/").as_deref(),
            Some("http://[::1]:8080/a")
        );
        for (u, home) in [
            ("https://other/a", "https://h/f"),
            ("https://h:8443/a", "https://h/f"),
            ("http://h:8080/a", "https://h:8080/f"),
            ("https://h.evil/a", "https://h/f"),
        ] {
            assert_eq!(on(u, home), None, "{u}");
        }
        assert_eq!(
            escape("http://h/été/my file%20.csv?q=a b"),
            "http://h/%C3%A9t%C3%A9/my%20file%20.csv?q=a%20b"
        );
    }
}
