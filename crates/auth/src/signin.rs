//! Sign-in of BIcraft's connectors to a data source: the client side of OAuth 2.0 for a native
//! application (docs/dev/sign-in.md).
//!
//! - **Authorization code with PKCE** (RFC 6749 §4.1, RFC 7636 `S256`, RFC 8252 for native
//!   apps): [`BrowserFlow::start`] listens on a loopback port (127.0.0.1, and `::1` on the same
//!   port when it can), builds the authorization URL with a fresh `state` and code challenge, and
//!   [`BrowserFlow::finish`] waits for the browser's redirect to `http://localhost:<port>/`,
//!   checks `state`, then exchanges the code with the verifier.
//! - **Device authorization grant** (RFC 8628): [`DeviceFlow::start`] asks for a user code the
//!   user types at the provider's verification page on any device; [`DeviceFlow::finish`] polls
//!   the token endpoint at the interval the provider gives.
//! - **Refresh** (RFC 6749 §6): [`refresh`] trades a refresh token for a new access token.
//!
//! The first provider is Microsoft Entra ID (organizational accounts, [`Endpoints::entra`]: the
//! v2.0 endpoints of an authority and tenant, as Microsoft Learn's *Microsoft identity platform*
//! pages document them). Requests go over HTTPS (rustls, bundled Mozilla roots); plain `http://`
//! only to a loopback host (tests run a local provider, [`crate::fake_provider`]).
//!
//! Nothing here logs, prints or returns a token, a code or a verifier: [`Token`]'s `Debug` hides
//! it, and errors carry the provider's error code and a clipped description only.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use serde_json::{Map, Value};

use crate::b64;
use crate::oidc::{fetchable, now_secs};

/// Microsoft Entra ID's public cloud authority.
pub const ENTRA_AUTHORITY: &str = "https://login.microsoftonline.com";
/// The tenant used when none is given: work and school accounts of any organization.
pub const ENTRA_DEFAULT_TENANT: &str = "organizations";
/// The scope of an Azure SQL Database access token (Microsoft Learn, *Microsoft Entra
/// authentication with Azure SQL*).
pub const AZURE_SQL_SCOPE: &str = "https://database.windows.net/.default";

/// Largest token endpoint answer read (bytes).
const MAX_ANSWER: u64 = 256 * 1024;
/// Network timeout of one request to the provider.
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest request head the loopback listener reads (bytes).
const MAX_REDIRECT_HEAD: usize = 16 * 1024;
/// Most connections the loopback listener answers before giving up.
const MAX_REDIRECT_CONNECTIONS: usize = 64;
/// Longest token, code or account name accepted from a provider (bytes).
const MAX_TOKEN: usize = 64 * 1024;
/// Longest error description shown (characters).
const MAX_DESCRIPTION: usize = 300;

/// A secret text (an access or refresh token, a code, a verifier): never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    pub fn new(s: &str) -> Self {
        Self(s.to_string())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(<redacted>)")
    }
}

/// An authorization server's endpoints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
    /// The device authorization endpoint (RFC 8628), when the provider has one.
    pub device: Option<String>,
}

/// Whether `tenant` is a tenant name Entra accepts in a path: a GUID, a domain, `common`,
/// `organizations` or `consumers`.
fn valid_tenant(tenant: &str) -> bool {
    !tenant.is_empty()
        && tenant.len() <= 256
        && tenant
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
}

impl Endpoints {
    /// The Microsoft identity platform (v2.0) endpoints of `tenant` under `authority`
    /// (`https://login.microsoftonline.com`, a sovereign cloud's, or a local test provider).
    pub fn entra(authority: &str, tenant: &str) -> Result<Self, String> {
        let authority = authority.trim().trim_end_matches('/');
        if !fetchable(authority) || authority.contains('?') {
            return Err(format!(
                "the authority must be an https URL (http only for a loopback host), not `{}`",
                clip(authority, 200)
            ));
        }
        let tenant = tenant.trim();
        if !valid_tenant(tenant) {
            return Err("the tenant must be a tenant id, a domain, `organizations` or `common`".into());
        }
        let base = format!("{authority}/{tenant}/oauth2/v2.0");
        Ok(Self {
            authorize: format!("{base}/authorize"),
            token: format!("{base}/token"),
            device: Some(format!("{base}/devicecode")),
        })
    }

    /// Whether every endpoint may be fetched (https, or http on a loopback host).
    pub fn check(&self) -> Result<(), String> {
        let ok = fetchable(&self.authorize)
            && fetchable(&self.token)
            && self.device.as_deref().is_none_or(fetchable);
        if ok {
            Ok(())
        } else {
            Err("the provider's endpoints must be https URLs (http only for a loopback host)".into())
        }
    }
}

/// A public client registered with the provider (no client secret: RFC 8252 §8.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub endpoints: Endpoints,
    pub client_id: String,
    /// The scopes asked for (`offline_access` and `openid profile` are added).
    pub scopes: Vec<String>,
}

impl Client {
    pub fn new(endpoints: Endpoints, client_id: &str, scopes: Vec<String>) -> Result<Self, String> {
        endpoints.check()?;
        let client_id = client_id.trim();
        if client_id.is_empty() || client_id.len() > 256 || !client_id.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("the client id must be 1 to 256 printable characters".into());
        }
        if scopes.is_empty() || scopes.len() > 16 {
            return Err("give 1 to 16 scopes".into());
        }
        for s in &scopes {
            if s.is_empty()
                || s.len() > 512
                || !s.bytes().all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\')
            {
                return Err(format!("`{}` is not a scope", clip(s, 80)));
            }
        }
        Ok(Self {
            endpoints,
            client_id: client_id.to_string(),
            scopes,
        })
    }

    /// The `scope` parameter: the resource scopes, then `openid profile offline_access` (a
    /// refresh token and the account's name).
    fn scope(&self) -> String {
        let mut all: Vec<&str> = self.scopes.iter().map(String::as_str).collect();
        for extra in ["openid", "profile", "offline_access"] {
            if !all.contains(&extra) {
                all.push(extra);
            }
        }
        all.join(" ")
    }
}

/// The scope of a resource's access token: `<scheme>://<host>/.default` (Entra's form for a
/// resource's delegated permissions), e.g. SharePoint Online's for a site URL.
pub fn default_scope(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    if host.is_empty()
        || host.contains('@')
        || !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
    {
        return None;
    }
    Some(format!(
        "{}://{}/.default",
        scheme.to_ascii_lowercase(),
        host.to_ascii_lowercase()
    ))
}

/// What a successful sign-in or refresh gives.
#[derive(Debug, Clone)]
pub struct Tokens {
    pub access: Token,
    /// A refresh token, when the provider issued one (else the last one stays valid).
    pub refresh: Option<Token>,
    /// When the access token expires (seconds since the Unix epoch).
    pub expires_at: i64,
    /// The account's name from the ID token (`preferred_username`, `upn` or `email`), for
    /// display only.
    pub account: Option<String>,
}

/// Why a sign-in failed. Never holds a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInError {
    /// The provider's error code (`invalid_grant`, `access_denied`, …) when it gave one.
    pub code: Option<String>,
    pub message: String,
}

impl SignInError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            code: None,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for SignInError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// `s` cut to `n` characters.
fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(n).collect();
        out.push('…');
        out
    }
}

fn random(n: usize) -> Result<Vec<u8>, SignInError> {
    let mut b = vec![0u8; n];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| SignInError::new("the system random generator failed"))?;
    Ok(b)
}

/// The S256 code challenge of a verifier (RFC 7636 §4.2).
pub fn code_challenge(verifier: &str) -> String {
    b64::encode(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, verifier.as_bytes()).as_ref())
}

/// Percent-encodes `s` for a URL query or a form body (RFC 3986 unreserved characters kept).
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Decodes a query or form value (`%XX` and `+`).
pub fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0usize;
    while let Some(&c) = b.get(i) {
        let hex = |j: usize| b.get(j).and_then(|x| char::from(*x).to_digit(16));
        match (c, hex(i.saturating_add(1)), hex(i.saturating_add(2))) {
            (b'%', Some(h), Some(l)) => {
                out.push(u8::try_from(h.saturating_mul(16).saturating_add(l)).unwrap_or(b'?'));
                i = i.saturating_add(3);
            }
            (b'+', _, _) => {
                out.push(b' ');
                i = i.saturating_add(1);
            }
            _ => {
                out.push(c);
                i = i.saturating_add(1);
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The pairs of a query string or form body, decoded.
pub fn pairs(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|kv| !kv.is_empty())
        .take(64)
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (decode(k), decode(v))
        })
        .collect()
}

pub(crate) fn form(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn agent(url: &str) -> ureq::Agent {
    let https = url.get(..8).is_some_and(|h| h.eq_ignore_ascii_case("https://"));
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .https_only(https)
        .max_redirects(0)
        .proxy(None)
        .timeout_global(Some(HTTP_TIMEOUT))
        .user_agent(concat!("bicraft/", env!("CARGO_PKG_VERSION")))
        .build();
    bicraft_env::authority::http_agent(config)
}

/// POSTs a form to `url` and reads its JSON answer: (status, object).
fn post(url: &str, fields: &[(&str, &str)]) -> Result<(u16, Map<String, Value>), SignInError> {
    if !fetchable(url) {
        return Err(SignInError::new("the provider's endpoint must be an https URL"));
    }
    let resp = agent(url)
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("Accept", "application/json")
        .send(form(fields).as_bytes())
        // the message names the host and the transport failure, never the body sent
        .map_err(|e| {
            SignInError::new(format!(
                "cannot reach the sign-in provider ({})",
                clip(&e.to_string(), 200)
            ))
        })?;
    let status = resp.status().as_u16();
    let bytes = resp
        .into_body()
        .into_with_config()
        .limit(MAX_ANSWER)
        .read_to_vec()
        .map_err(|_| SignInError::new("the sign-in provider's answer could not be read"))?;
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(o)) => Ok((status, o)),
        _ => Err(SignInError::new(format!(
            "the sign-in provider answered {status} without a JSON object"
        ))),
    }
}

fn text<'a>(o: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}

/// A number given as a JSON number or a string (Entra's v1 endpoints send strings).
fn number(o: &Map<String, Value>, k: &str) -> Option<i64> {
    match o.get(k)? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// The OAuth error of an answer (RFC 6749 §5.2), its description clipped.
fn oauth_error(status: u16, o: &Map<String, Value>) -> SignInError {
    let code = text(o, "error").map(|c| clip(c, 64));
    let description = text(o, "error_description")
        // Entra puts a trace id and timestamp on later lines
        .map(|d| clip(d.lines().next().unwrap_or(d).trim(), MAX_DESCRIPTION));
    let message = match (&code, description) {
        (Some(c), Some(d)) => format!("the sign-in provider refused ({c}): {d}"),
        (Some(c), None) => format!("the sign-in provider refused ({c})"),
        (None, _) => format!("the sign-in provider answered {status}"),
    };
    SignInError { code, message }
}

/// A token, bounded and printable.
fn token_field(o: &Map<String, Value>, k: &str) -> Option<Token> {
    text(o, k)
        .filter(|t| !t.is_empty() && t.len() <= MAX_TOKEN && t.bytes().all(|b| b.is_ascii_graphic()))
        .map(Token::new)
}

/// The account name of an ID token's payload, unverified: shown to the user only (the token
/// came straight from the token endpoint over TLS, OpenID Connect Core §3.1.3.7).
fn account(id_token: Option<&str>) -> Option<String> {
    let payload = id_token?.split('.').nth(1)?;
    let bytes = b64::decode(payload)?;
    let claims: Map<String, Value> = serde_json::from_slice(&bytes).ok()?;
    ["preferred_username", "upn", "email"]
        .iter()
        .find_map(|k| text(&claims, k))
        .filter(|a| !a.is_empty() && a.len() <= 256 && !a.chars().any(char::is_control))
        .map(str::to_string)
}

/// A token endpoint's successful answer (RFC 6749 §5.1).
fn tokens(o: &Map<String, Value>) -> Result<Tokens, SignInError> {
    let access = token_field(o, "access_token")
        .ok_or_else(|| SignInError::new("the sign-in provider's answer has no usable access token"))?;
    if let Some(t) = text(o, "token_type")
        && !t.eq_ignore_ascii_case("bearer")
    {
        return Err(SignInError::new(format!(
            "the sign-in provider issued a `{}` token; bicraft sends bearer tokens only",
            clip(t, 32)
        )));
    }
    let lifetime = number(o, "expires_in").unwrap_or(3600).clamp(0, 366 * 86_400);
    Ok(Tokens {
        access,
        refresh: token_field(o, "refresh_token"),
        expires_at: now_secs().saturating_add(lifetime),
        account: account(text(o, "id_token")),
    })
}

/// Exchanges a grant at the token endpoint.
fn grant(client: &Client, fields: &[(&str, &str)]) -> Result<Tokens, SignInError> {
    let (status, o) = post(&client.endpoints.token, fields)?;
    if status == 200 && o.get("error").is_none() {
        tokens(&o)
    } else {
        Err(oauth_error(status, &o))
    }
}

/// A new access token from a refresh token (RFC 6749 §6).
pub fn refresh(client: &Client, refresh_token: &Token) -> Result<Tokens, SignInError> {
    let scope = client.scope();
    grant(
        client,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &client.client_id),
            ("refresh_token", refresh_token.expose()),
            ("scope", &scope),
        ],
    )
}

/// A sign-in in the system browser, waiting for its redirect on a loopback port.
pub struct BrowserFlow {
    listeners: Vec<TcpListener>,
    verifier: Token,
    state: String,
    redirect_uri: String,
    /// The page the user opens in the browser.
    pub authorize_url: String,
}

impl std::fmt::Debug for BrowserFlow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserFlow")
            .field("redirect_uri", &self.redirect_uri)
            .finish_non_exhaustive()
    }
}

/// Whether the caller gave up.
fn cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

impl BrowserFlow {
    /// Binds a free loopback port and builds the authorization URL (PKCE `S256`, `state`).
    pub fn start(client: &Client) -> Result<Self, SignInError> {
        Self::start_on(client, 0)
    }

    /// [`BrowserFlow::start`] on loopback port `port` (0: any free port), for a provider that
    /// matches the redirect URI exactly, port included (a Salesforce connected app's callback
    /// URL `http://localhost:<port>/`).
    pub fn start_on(client: &Client, port: u16) -> Result<Self, SignInError> {
        let v4 = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
            .map_err(|e| SignInError::new(format!("cannot listen on a loopback port ({e})")))?;
        let port = v4
            .local_addr()
            .map_err(|e| SignInError::new(format!("cannot listen on a loopback port ({e})")))?
            .port();
        let mut listeners = vec![v4];
        // `localhost` may resolve to ::1 first in the browser
        if let Ok(v6) = TcpListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port))) {
            listeners.push(v6);
        }
        for l in &listeners {
            l.set_nonblocking(true)
                .map_err(|e| SignInError::new(format!("cannot listen on a loopback port ({e})")))?;
        }
        let verifier = b64::encode(&random(32)?);
        let state = b64::encode(&random(16)?);
        let redirect_uri = format!("http://localhost:{port}/");
        let authorize_url = format!(
            "{}{}{}",
            client.endpoints.authorize,
            if client.endpoints.authorize.contains('?') {
                "&"
            } else {
                "?"
            },
            form(&[
                ("client_id", &client.client_id),
                ("response_type", "code"),
                ("redirect_uri", &redirect_uri),
                ("response_mode", "query"),
                ("scope", &client.scope()),
                ("state", &state),
                ("code_challenge", &code_challenge(&verifier)),
                ("code_challenge_method", "S256"),
                ("prompt", "select_account"),
            ])
        );
        Ok(Self {
            listeners,
            verifier: Token(verifier),
            state,
            redirect_uri,
            authorize_url,
        })
    }

    /// The loopback address the provider redirects to.
    pub fn redirect_uri(&self) -> &str {
        &self.redirect_uri
    }

    /// Waits until `deadline` (or `cancel`) for the redirect, then exchanges its code.
    pub fn finish(
        self,
        client: &Client,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<Tokens, SignInError> {
        let code = self.wait(deadline, cancel)?;
        grant(
            client,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &client.client_id),
                ("code", code.expose()),
                ("redirect_uri", &self.redirect_uri),
                ("code_verifier", self.verifier.expose()),
                ("scope", &client.scope()),
            ],
        )
    }

    fn wait(&self, deadline: Instant, cancel: &AtomicBool) -> Result<Token, SignInError> {
        let mut answered = 0usize;
        loop {
            if cancelled(cancel) {
                return Err(SignInError::new("the sign-in was cancelled"));
            }
            if Instant::now() >= deadline {
                return Err(SignInError::new(
                    "the sign-in timed out: the browser did not come back to bicraft",
                ));
            }
            let mut idle = true;
            for l in &self.listeners {
                match l.accept() {
                    Ok((stream, peer)) => {
                        idle = false;
                        if !peer.ip().is_loopback() {
                            continue;
                        }
                        answered = answered.saturating_add(1);
                        if let Some(done) = self.redirect(stream) {
                            return done;
                        }
                        if answered >= MAX_REDIRECT_CONNECTIONS {
                            return Err(SignInError::new(
                                "the sign-in gave up: too many requests reached its loopback port",
                            ));
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(SignInError::new(format!("the loopback listener failed ({e})"))),
                }
            }
            if idle {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }

    /// One request on the loopback port: `Some` when it is the redirect (its code, or the
    /// provider's error), `None` for anything else (answered and ignored).
    fn redirect(&self, mut s: TcpStream) -> Option<Result<Token, SignInError>> {
        let _ = s.set_nonblocking(false);
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
        let mut head = Vec::new();
        let mut buf = [0u8; 2048];
        while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < MAX_REDIRECT_HEAD {
            match s.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => head.extend_from_slice(buf.get(..n).unwrap_or_default()),
            }
        }
        let line = String::from_utf8_lossy(&head);
        let target = line
            .lines()
            .next()
            .and_then(|l| l.strip_prefix("GET "))
            .and_then(|l| l.split(' ').next())
            .unwrap_or("");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if path != "/" {
            reply(&mut s, 404, "Not found.");
            return None;
        }
        let q = pairs(query);
        let get = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        if get("state") != Some(self.state.as_str()) {
            reply(
                &mut s,
                400,
                "This sign-in link is not the one BIcraft is waiting for.",
            );
            return None;
        }
        if let Some(code) = get("code").filter(|c| !c.is_empty() && c.len() <= MAX_TOKEN) {
            reply(
                &mut s,
                200,
                "Signed in. You can close this window and return to BIcraft. / Connexion réussie. Vous pouvez fermer cette fenêtre et revenir à BIcraft.",
            );
            return Some(Ok(Token::new(code)));
        }
        reply(
            &mut s,
            200,
            "The sign-in did not complete. Return to BIcraft for details. / La connexion n'a pas abouti. Revenez à BIcraft pour en savoir plus.",
        );
        let mut o = Map::new();
        for k in ["error", "error_description"] {
            if let Some(v) = get(k) {
                o.insert(k.into(), Value::String(v.to_string()));
            }
        }
        if o.is_empty() {
            o.insert("error".into(), Value::String("invalid_request".into()));
        }
        Some(Err(oauth_error(400, &o)))
    }
}

/// A plain answer on the loopback port.
fn reply(s: &mut TcpStream, status: u16, message: &str) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        _ => "Not Found",
    };
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>BIcraft</title></head><body><p>{message}</p></body></html>"
    );
    let _ = write!(
        s,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.flush();
}

/// A device code sign-in: the user opens [`DeviceFlow::verification_uri`] on any device and
/// types [`DeviceFlow::user_code`].
pub struct DeviceFlow {
    device_code: Token,
    pub user_code: String,
    pub verification_uri: String,
    /// The provider's instructions, when it gives some.
    pub message: Option<String>,
    pub expires_at: Instant,
    interval: Duration,
}

impl std::fmt::Debug for DeviceFlow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceFlow")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .finish_non_exhaustive()
    }
}

impl DeviceFlow {
    /// Asks the provider for a device code (RFC 8628 §3.1).
    pub fn start(client: &Client) -> Result<Self, SignInError> {
        let url = client
            .endpoints
            .device
            .as_deref()
            .ok_or_else(|| SignInError::new("this sign-in provider has no device code endpoint"))?;
        let (status, o) = post(
            url,
            &[("client_id", &client.client_id), ("scope", &client.scope())],
        )?;
        if status != 200 || o.get("error").is_some() {
            return Err(oauth_error(status, &o));
        }
        let device_code = token_field(&o, "device_code")
            .ok_or_else(|| SignInError::new("the sign-in provider gave no device code"))?;
        let printable = |k: &str| {
            text(&o, k)
                .filter(|v| !v.is_empty() && v.len() <= 2048 && !v.chars().any(char::is_control))
                .map(str::to_string)
        };
        let user_code = printable("user_code")
            .ok_or_else(|| SignInError::new("the sign-in provider gave no user code"))?;
        let verification_uri = printable("verification_uri")
            .or_else(|| printable("verification_url"))
            .filter(|u| u.starts_with("https://") || fetchable(u))
            .ok_or_else(|| SignInError::new("the sign-in provider gave no https verification page"))?;
        let lifetime = number(&o, "expires_in").unwrap_or(900).clamp(30, 3600);
        let interval = number(&o, "interval").unwrap_or(5).clamp(1, 60);
        Ok(Self {
            device_code,
            user_code,
            verification_uri,
            message: printable("message").map(|m| clip(&m, 500)),
            expires_at: Instant::now() + Duration::from_secs(lifetime.unsigned_abs()),
            interval: Duration::from_secs(interval.unsigned_abs()),
        })
    }

    /// Polls the token endpoint until the user approves, refuses, the code expires, `deadline`
    /// passes or `cancel` is set (RFC 8628 §3.4, §3.5).
    pub fn finish(
        mut self,
        client: &Client,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<Tokens, SignInError> {
        let deadline = deadline.min(self.expires_at);
        loop {
            let wake = Instant::now() + self.interval;
            while Instant::now() < wake {
                if cancelled(cancel) {
                    return Err(SignInError::new("the sign-in was cancelled"));
                }
                if Instant::now() >= deadline {
                    return Err(SignInError::new(
                        "the device code expired before the sign-in completed",
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            match grant(
                client,
                &[
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("client_id", &client.client_id),
                    ("device_code", self.device_code.expose()),
                ],
            ) {
                Ok(t) => return Ok(t),
                Err(e) if e.code.as_deref() == Some("authorization_pending") => {}
                Err(e) if e.code.as_deref() == Some("slow_down") => {
                    self.interval = self
                        .interval
                        .saturating_add(Duration::from_secs(5))
                        .min(Duration::from_secs(60));
                }
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_and_encodings() {
        // RFC 7636 appendix B
        assert_eq!(
            code_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(encode("a b/c=d&é"), "a%20b%2Fc%3Dd%26%C3%A9");
        assert_eq!(decode("a+b%2Fc%3D%zz"), "a b/c=%zz");
        assert_eq!(
            pairs("code=x%2By&state=s&&e"),
            [
                ("code".to_string(), "x+y".to_string()),
                ("state".to_string(), "s".to_string()),
                ("e".to_string(), String::new()),
            ]
        );
    }

    #[test]
    fn entra_endpoints_and_scopes() {
        let e = Endpoints::entra("https://login.microsoftonline.com/", "contoso.example").unwrap();
        assert_eq!(
            e.token,
            "https://login.microsoftonline.com/contoso.example/oauth2/v2.0/token"
        );
        assert!(Endpoints::entra("http://login.example.com", "x").is_err());
        assert!(Endpoints::entra("https://login.example.com", "a/b").is_err());
        assert!(Endpoints::entra("https://login.example.com", "").is_err());
        assert!(Endpoints::entra("http://127.0.0.1:9", "t").is_ok());
        assert_eq!(
            default_scope("https://Contoso.SharePoint.com/sites/a?x=1").as_deref(),
            Some("https://contoso.sharepoint.com/.default")
        );
        assert!(default_scope("ftp://x/y").is_none());
        let c = Client::new(e.clone(), "id", vec![AZURE_SQL_SCOPE.into()]).unwrap();
        assert_eq!(
            c.scope(),
            format!("{AZURE_SQL_SCOPE} openid profile offline_access")
        );
        assert!(Client::new(e.clone(), " ", vec!["s".into()]).is_err());
        assert!(Client::new(e, "id", vec!["a b".into()]).is_err());
    }

    #[test]
    fn answers_and_errors_never_show_tokens() {
        let o: Map<String, Value> = serde_json::from_str(
            r#"{"access_token":"at-secret","refresh_token":"rt-secret","expires_in":"60","token_type":"Bearer",
                "id_token":"x.eyJwcmVmZXJyZWRfdXNlcm5hbWUiOiJhQGIuZXhhbXBsZSJ9.y"}"#,
        )
        .unwrap();
        let t = tokens(&o).unwrap();
        assert_eq!(t.account.as_deref(), Some("a@b.example"));
        assert!(t.expires_at > now_secs() && t.expires_at <= now_secs() + 60);
        assert!(!format!("{t:?}").contains("secret"));
        let bad: Map<String, Value> =
            serde_json::from_str(r#"{"access_token":"a","token_type":"mac"}"#).unwrap();
        assert!(tokens(&bad).is_err());
        let err: Map<String, Value> = serde_json::from_str(
            r#"{"error":"invalid_grant","error_description":"AADSTS70008: expired.\r\nTrace ID: 1"}"#,
        )
        .unwrap();
        let e = oauth_error(400, &err);
        assert_eq!(e.code.as_deref(), Some("invalid_grant"));
        assert_eq!(
            e.message,
            "the sign-in provider refused (invalid_grant): AADSTS70008: expired."
        );
    }

    fn client(p: &crate::fake_provider::FakeProvider) -> Client {
        Client::new(
            Endpoints::entra(&p.authority(), "contoso.example").unwrap(),
            crate::fake_provider::CLIENT_ID,
            vec![AZURE_SQL_SCOPE.into()],
        )
        .unwrap()
    }

    #[test]
    fn browser_flow_with_pkce_then_refresh() {
        let p = crate::fake_provider::start().unwrap();
        let c = client(&p);
        let flow = BrowserFlow::start(&c).unwrap();
        assert!(flow.authorize_url.contains("code_challenge_method=S256"));
        assert!(flow.redirect_uri().starts_with("http://localhost:"));
        let url = flow.authorize_url.clone();
        // a stray request and a forged redirect are answered and ignored
        let port = flow
            .redirect_uri()
            .trim_start_matches("http://localhost:")
            .trim_end_matches('/')
            .to_string();
        let browser = std::thread::spawn(move || {
            let mut s = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
            s.write_all(b"GET /?code=forged&state=wrong HTTP/1.1\r\n\r\n")
                .unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            assert!(out.starts_with("HTTP/1.1 400"), "{out}");
            crate::fake_provider::browse(&url).unwrap()
        });
        let t = flow
            .finish(
                &c,
                Instant::now() + Duration::from_secs(30),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(browser.join().unwrap(), 200);
        assert!(p.valid(t.access.expose(), AZURE_SQL_SCOPE));
        assert_eq!(t.account.as_deref(), Some(crate::fake_provider::ACCOUNT));
        let rt = t.refresh.clone().unwrap();
        let t2 = refresh(&c, &rt).unwrap();
        assert_ne!(t2.access, t.access);
        assert!(p.valid(t2.access.expose(), AZURE_SQL_SCOPE));
        // the provider rotated the refresh token: the old one is refused, without its text
        let e = refresh(&c, &rt).unwrap_err();
        assert_eq!(e.code.as_deref(), Some("invalid_grant"));
        assert!(!e.message.contains(rt.expose()));
        assert_eq!(
            p.grants(),
            ["authorization_code", "refresh_token", "refresh_token"]
        );
    }

    #[test]
    fn browser_flow_times_out_and_cancels() {
        let p = crate::fake_provider::start().unwrap();
        let c = client(&p);
        let e = BrowserFlow::start(&c)
            .unwrap()
            .finish(
                &c,
                Instant::now() + Duration::from_millis(200),
                &AtomicBool::new(false),
            )
            .unwrap_err();
        assert!(e.message.contains("timed out"), "{e}");
        let e = BrowserFlow::start(&c)
            .unwrap()
            .finish(
                &c,
                Instant::now() + Duration::from_secs(30),
                &AtomicBool::new(true),
            )
            .unwrap_err();
        assert!(e.message.contains("cancelled"), "{e}");
    }

    #[test]
    fn device_flow_polls_until_approved() {
        let p = Arc::new(crate::fake_provider::start().unwrap());
        let c = client(&p);
        let flow = DeviceFlow::start(&c).unwrap();
        assert!(!flow.user_code.is_empty());
        assert!(flow.verification_uri.ends_with("/devicelogin"));
        let code = flow.user_code.clone();
        let p2 = Arc::clone(&p);
        let approver = std::thread::spawn(move || {
            while p2.pending_polls() == 0 {
                std::thread::sleep(Duration::from_millis(50));
            }
            assert!(p2.approve(&code));
        });
        let t = flow
            .finish(
                &c,
                Instant::now() + Duration::from_secs(30),
                &AtomicBool::new(false),
            )
            .unwrap();
        approver.join().unwrap();
        assert!(p.valid(t.access.expose(), AZURE_SQL_SCOPE));
        assert!(p.pending_polls() >= 1);
    }

    use std::sync::Arc;
}
