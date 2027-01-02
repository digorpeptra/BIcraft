//! A local OAuth 2.0 provider for tests (feature `fake-provider`): Entra-shaped v2.0 endpoints
//! (`/<tenant>/oauth2/v2.0/authorize`, `/token`, `/devicecode`) on 127.0.0.1, written for
//! BIcraft's tests from RFC 6749, 7636 and 8628. It checks the client id, the redirect URI and
//! the PKCE verifier, issues random access and refresh tokens and an ID token signed with an
//! Ed25519 key generated at start, and records what it saw. No real provider is involved.
//!
//! [`browse`] plays the browser: it opens an authorization URL and follows the provider's
//! redirect to the loopback address.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use serde_json::json;

use crate::b64;
use crate::signin::{code_challenge, pairs};

/// The client id the provider accepts.
pub const CLIENT_ID: &str = "11111111-2222-3333-4444-555555555555";
/// The secret by which that application signs in as a service.
pub const SECRET: &str = "made-up~secret_of.the-service";
/// The account it signs in.
pub const ACCOUNT: &str = "ada@contoso.example";

#[derive(Default)]
struct State {
    /// code -> (redirect_uri, challenge, scope)
    codes: HashMap<String, (String, String, String)>,
    /// device_code -> (user_code, approved, scope)
    devices: HashMap<String, (String, bool, String)>,
    /// refresh token -> scope
    refresh: HashMap<String, String>,
    /// access token -> scope
    access: HashMap<String, String>,
    /// grant types seen at the token endpoint, in order
    grants: Vec<String>,
    /// The certificates of the application: their digest, and their public key.
    certificates: HashMap<String, Vec<u8>>,
    /// polls answered `authorization_pending`
    pending_polls: usize,
}

/// A running provider; it stops with the test process.
pub struct FakeProvider {
    pub port: u16,
    /// Lifetime of the access tokens it issues (seconds).
    lifetime: Arc<Mutex<i64>>,
    state: Arc<Mutex<State>>,
    /// The public key of its ID tokens.
    pub public_key: Vec<u8>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match m.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

fn random_text(prefix: &str) -> String {
    let mut b = [0u8; 24];
    let _ = SystemRandom::new().fill(&mut b);
    format!("{prefix}{}", b64::encode(&b))
}

impl FakeProvider {
    /// The authority to give [`crate::signin::Endpoints::entra`].
    pub fn authority(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Whether `token` is an access token it issued for `scope`.
    pub fn valid(&self, token: &str, scope: &str) -> bool {
        lock(&self.state)
            .access
            .get(token)
            .is_some_and(|s| s.split(' ').any(|x| x == scope))
    }

    /// The access tokens it issued.
    pub fn issued(&self) -> Vec<String> {
        lock(&self.state).access.keys().cloned().collect()
    }

    /// The grant types used at its token endpoint, in order.
    pub fn grants(&self) -> Vec<String> {
        lock(&self.state).grants.clone()
    }

    /// Approves the device sign-in of `user_code`, as the user would on the verification page.
    pub fn approve(&self, user_code: &str) -> bool {
        let mut s = lock(&self.state);
        let mut found = false;
        for v in s.devices.values_mut() {
            if v.0 == user_code {
                v.1 = true;
                found = true;
            }
        }
        found
    }

    /// Polls answered "authorization pending" so far.
    pub fn pending_polls(&self) -> usize {
        lock(&self.state).pending_polls
    }

    /// Sets the lifetime of the next access tokens (0: expired at once).
    pub fn set_lifetime(&self, secs: i64) {
        *lock(&self.lifetime) = secs;
    }

    /// Registers a certificate of the application: its bytes, and its RSA public key.
    pub fn trust(&self, certificate: &[u8], public_key: &[u8]) {
        let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, certificate);
        let all = &mut lock(&self.state).certificates;
        all.insert(b64::encode(digest.as_ref()), public_key.to_vec());
    }

    /// Forgets every refresh token (as a revocation would).
    pub fn revoke_all(&self) {
        lock(&self.state).refresh.clear();
    }
}

/// Starts a provider on an ephemeral port of 127.0.0.1.
pub fn start() -> std::io::Result<FakeProvider> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| std::io::Error::other("key generation"))?;
    let key = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(|_| std::io::Error::other("key"))?;
    let public_key = key.public_key().as_ref().to_vec();
    let key = Arc::new(key);
    let state = Arc::new(Mutex::new(State::default()));
    let lifetime = Arc::new(Mutex::new(3600i64));
    let (s2, l2) = (Arc::clone(&state), Arc::clone(&lifetime));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (state, lifetime, key) = (Arc::clone(&s2), Arc::clone(&l2), Arc::clone(&key));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(stream, &state, &lifetime, &key, port);
            });
        }
    });
    Ok(FakeProvider {
        port,
        lifetime,
        state,
        public_key,
    })
}

struct Req {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    form: Vec<(String, String)>,
}

fn read_request(s: &mut TcpStream) -> std::io::Result<Req> {
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        let n = s.read(&mut chunk)?;
        if n == 0 || buf.len() > 1 << 20 {
            return Err(std::io::Error::other("bad request"));
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.lines();
    let first = lines.next().unwrap_or("");
    let mut parts = first.split(' ');
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();
    let length = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(n, _)| n.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buf[head_end..].to_vec();
    while body.len() < length {
        let n = s.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    let (path, q) = target.split_once('?').unwrap_or((&target, ""));
    Ok(Req {
        method,
        path: path.to_string(),
        query: pairs(q),
        form: pairs(&String::from_utf8_lossy(&body)),
    })
}

fn respond(s: &mut TcpStream, status: u16, extra: &str, body: &str) -> std::io::Result<()> {
    write!(
        s,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}",
        body.len()
    )?;
    s.flush()
}

fn error(s: &mut TcpStream, code: &str) -> std::io::Result<()> {
    respond(
        s,
        400,
        "",
        &json!({"error": code, "error_description": format!("AADSTS00000: {code} (fake provider).\r\nTrace ID: 0")})
            .to_string(),
    )
}

fn id_token(key: &Ed25519KeyPair, port: u16) -> String {
    let header = b64::encode(json!({"alg": "EdDSA", "typ": "JWT"}).to_string().as_bytes());
    let claims = b64::encode(
        json!({
            "iss": format!("http://127.0.0.1:{port}/v2.0"),
            "aud": CLIENT_ID,
            "preferred_username": ACCOUNT,
        })
        .to_string()
        .as_bytes(),
    );
    let input = format!("{header}.{claims}");
    let sig = key.sign(input.as_bytes());
    format!("{input}.{}", b64::encode(sig.as_ref()))
}

fn serve(
    mut s: TcpStream,
    state: &Mutex<State>,
    lifetime: &Mutex<i64>,
    key: &Ed25519KeyPair,
    port: u16,
) -> std::io::Result<()> {
    let r = read_request(&mut s)?;
    let get = |v: &[(String, String)], k: &str| v.iter().find(|(n, _)| n == k).map(|(_, x)| x.clone());
    let endpoint = r.path.rsplit('/').next().unwrap_or("");
    match (r.method.as_str(), endpoint) {
        ("GET", "authorize") => {
            let q = &r.query;
            let (Some(redirect), Some(state_param), Some(challenge), Some(scope)) = (
                get(q, "redirect_uri"),
                get(q, "state"),
                get(q, "code_challenge"),
                get(q, "scope"),
            ) else {
                return error(&mut s, "invalid_request");
            };
            if get(q, "client_id").as_deref() != Some(CLIENT_ID)
                || get(q, "code_challenge_method").as_deref() != Some("S256")
                || !redirect.starts_with("http://localhost:")
            {
                return error(&mut s, "invalid_client");
            }
            let code = random_text("code-");
            lock(state)
                .codes
                .insert(code.clone(), (redirect.clone(), challenge, scope));
            let location = format!(
                "{redirect}?code={}&state={}",
                bicraft_env::encode::url_part(&code),
                bicraft_env::encode::url_part(&state_param)
            );
            respond(&mut s, 302, &format!("Location: {location}\r\n"), "")
        }
        ("POST", "devicecode") => {
            if get(&r.form, "client_id").as_deref() != Some(CLIENT_ID) {
                return error(&mut s, "invalid_client");
            }
            let device = random_text("device-");
            let user_code = random_text("")
                .chars()
                .filter(char::is_ascii_alphabetic)
                .take(8)
                .collect::<String>();
            let scope = get(&r.form, "scope").unwrap_or_default();
            lock(state)
                .devices
                .insert(device.clone(), (user_code.clone(), false, scope));
            respond(
                &mut s,
                200,
                "",
                &json!({
                    "device_code": device,
                    "user_code": user_code,
                    "verification_uri": format!("http://127.0.0.1:{port}/devicelogin"),
                    "expires_in": 900,
                    "interval": 1,
                    "message": format!("Open the page and enter the code {user_code}."),
                })
                .to_string(),
            )
        }
        ("POST", "token") => {
            let f = &r.form;
            if get(f, "client_id").as_deref() != Some(CLIENT_ID) {
                return error(&mut s, "invalid_client");
            }
            let grant = get(f, "grant_type").unwrap_or_default();
            lock(state).grants.push(grant.clone());
            let scope = match grant.as_str() {
                "authorization_code" => {
                    let code = get(f, "code").unwrap_or_default();
                    let Some((redirect, challenge, scope)) = lock(state).codes.remove(&code) else {
                        return error(&mut s, "invalid_grant");
                    };
                    let verifier = get(f, "code_verifier").unwrap_or_default();
                    if code_challenge(&verifier) != challenge || get(f, "redirect_uri") != Some(redirect) {
                        return error(&mut s, "invalid_grant");
                    }
                    scope
                }
                "refresh_token" => {
                    let rt = get(f, "refresh_token").unwrap_or_default();
                    let Some(scope) = lock(state).refresh.remove(&rt) else {
                        return error(&mut s, "invalid_grant");
                    };
                    scope
                }
                "urn:ietf:params:oauth:grant-type:device_code" => {
                    let device = get(f, "device_code").unwrap_or_default();
                    let mut st = lock(state);
                    let Some((_, approved, scope)) = st.devices.get(&device).cloned() else {
                        drop(st);
                        return error(&mut s, "expired_token");
                    };
                    if !approved {
                        st.pending_polls += 1;
                        drop(st);
                        return error(&mut s, "authorization_pending");
                    }
                    st.devices.remove(&device);
                    scope
                }
                // the application itself: its secret, or what it signs with its certificate
                "client_credentials" => {
                    let scope = get(f, "scope").unwrap_or_default();
                    let proven = match get(f, "client_secret") {
                        Some(secret) => secret == SECRET,
                        None => {
                            get(f, "client_assertion_type").as_deref()
                                == Some("urn:ietf:params:oauth:client-assertion-type:jwt-bearer")
                                && asserted(
                                    &get(f, "client_assertion").unwrap_or_default(),
                                    &lock(state).certificates,
                                    &format!("http://127.0.0.1:{port}{}", r.path),
                                )
                        }
                    };
                    if !proven {
                        return error(&mut s, "invalid_client");
                    }
                    if !scope.ends_with("/.default") || scope.contains(' ') {
                        return error(&mut s, "invalid_scope");
                    }
                    let access = random_text("at-");
                    lock(state).access.insert(access.clone(), scope);
                    let expires = *lock(lifetime);
                    let answer =
                        json!({"token_type": "Bearer", "expires_in": expires, "access_token": access});
                    return respond(&mut s, 200, "", &answer.to_string());
                }
                _ => return error(&mut s, "unsupported_grant_type"),
            };
            let access = random_text("at-");
            let refresh = random_text("rt-");
            {
                let mut st = lock(state);
                st.access.insert(access.clone(), scope.clone());
                st.refresh.insert(refresh.clone(), scope.clone());
            }
            let expires = *lock(lifetime);
            respond(
                &mut s,
                200,
                "",
                &json!({
                    "token_type": "Bearer",
                    "scope": scope,
                    "expires_in": expires,
                    "access_token": access,
                    "refresh_token": refresh,
                    "id_token": id_token(key, port),
                })
                .to_string(),
            )
        }
        _ => respond(&mut s, 404, "", "{}"),
    }
}

/// Whether `jwt` is a token of the application for this endpoint, signed with one of its certificates.
fn asserted(jwt: &str, certificates: &HashMap<String, Vec<u8>>, endpoint: &str) -> bool {
    let part = |n: usize| {
        let bytes = b64::decode(jwt.split('.').nth(n)?)?;
        serde_json::from_slice::<serde_json::Value>(&bytes).ok()
    };
    let (Some(head), Some(claims)) = (part(0), part(1)) else {
        return false;
    };
    let key = head["x5t#S256"].as_str().and_then(|t| certificates.get(t));
    let signed = jwt
        .rsplit_once('.')
        .and_then(|(text, signature)| Some((text, b64::decode(signature)?)));
    let now = crate::oidc::now_secs();
    let (Some(key), Some((text, signature))) = (key, signed) else {
        return false;
    };
    head["alg"] == "PS256"
        && claims["iss"] == CLIENT_ID
        && claims["sub"] == CLIENT_ID
        && claims["aud"] == endpoint
        && claims["exp"].as_i64().is_some_and(|t| t > now)
        && aws_lc_rs::signature::UnparsedPublicKey::new(&aws_lc_rs::signature::RSA_PSS_2048_8192_SHA256, key)
            .verify(text.as_bytes(), &signature)
            .is_ok()
}

/// Plays the browser: GETs `url` (the provider's authorization page), then the `Location` it
/// redirects to (the loopback address), and returns that last answer's status.
pub fn browse(url: &str) -> std::io::Result<u16> {
    let (status, location) = get(url)?;
    match location {
        Some(next) if status == 302 => Ok(get(&next)?.0),
        _ => Ok(status),
    }
}

/// One plain HTTP GET: the status and the `Location` header.
fn get(url: &str) -> std::io::Result<(u16, Option<String>)> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| std::io::Error::other("http only"))?;
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let addr = authority.replace("localhost", "127.0.0.1");
    let mut s = TcpStream::connect(&addr)?;
    s.set_read_timeout(Some(Duration::from_secs(30)))?;
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
    )?;
    let mut out = Vec::new();
    s.read_to_end(&mut out)?;
    let text = String::from_utf8_lossy(&out);
    let status = text.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let location = text
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(n, _)| n.eq_ignore_ascii_case("location"))
        .map(|(_, v)| v.trim().to_string());
    Ok((status, location))
}
