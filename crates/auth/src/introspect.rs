//! Token introspection (RFC 7662) for issuers whose access tokens are opaque (docs/server/auth.md,
//! "Opaque access tokens").
//!
//! Role: authenticate token (server)
//!
//! A bearer token that is not a JWT is sent to the introspection endpoint of each issuer that has
//! one (`POST`, `token=…&token_type_hint=access_token`, the client's credentials in HTTP Basic,
//! RFC 7662 §2.1). An answer with `active: true` is then checked like a JWT's claims (issuer when
//! present, times, audience, required claims and scopes). With `jwt`, the issuer's JWTs are asked
//! about as well, after their signature and times are checked here.
//! Answers are cached by the token's SHA-256 for a short time (`cache_secs`, at most 300, and never
//! past the token's `exp`), in a bounded map; a failed call is never cached. The client secret
//! comes from a file or an environment variable named in the configuration, never from a
//! command-line value, and is never logged.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::Secret;
use crate::oidc::{fetchable, now_secs};
use crate::tokens::digest;

/// Network timeout of one introspection call.
const TIMEOUT: Duration = Duration::from_secs(10);
/// Largest introspection answer read (bytes).
const MAX_ANSWER: u64 = 256 * 1024;
/// Cached answers at most (the expired ones go first, then the oldest).
pub const MAX_CACHED: usize = 4096;
/// Longest cache time of an answer (seconds).
pub const MAX_CACHE_SECS: u64 = 300;

/// The introspection settings of one issuer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntrospectionConfig {
    /// The endpoint (`https://…`, `http://` only for a loopback host).
    pub endpoint: String,
    pub client_id: String,
    pub client_secret: Secret,
    /// How long an answer is reused (seconds; default 60, at most [`MAX_CACHE_SECS`]; 0: never).
    pub cache_secs: u64,
    /// The issuer's JWTs are asked about too, once their signature and times hold (default false):
    /// the only way to see a revocation before `exp` when the issuer's access tokens are JWTs.
    pub jwt: bool,
}

impl IntrospectionConfig {
    pub fn check(&self, issuer: &str) -> Result<(), String> {
        if !fetchable(&self.endpoint) {
            return Err(format!(
                "OIDC issuer `{issuer}`: the introspection endpoint must be an https:// URL (http:// only for a loopback host)"
            ));
        }
        if self.client_id.is_empty() || self.client_secret.0.is_empty() {
            return Err(format!(
                "OIDC issuer `{issuer}`: introspection needs client_id and a client secret (client_secret_file or client_secret_env)"
            ));
        }
        if self.cache_secs > MAX_CACHE_SECS {
            return Err(format!(
                "OIDC issuer `{issuer}`: introspection cache_secs is at most {MAX_CACHE_SECS}"
            ));
        }
        Ok(())
    }
}

/// What the endpoint said about a token.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// `active: true`, with the answer's members as claims.
    Active(Map<String, Value>),
    /// `active: false` (or no `active: true`).
    Inactive,
}

struct Cached {
    answer: Answer,
    until: Instant,
}

/// The run-time side: the client and the cache.
pub struct Introspector {
    pub config: IntrospectionConfig,
    agent: ureq::Agent,
    cache: Mutex<HashMap<[u8; 32], Cached>>,
    trouble: Mutex<Trouble>,
}

/// Why the endpoint could not be asked last, for the operator: the caller is only told that it
/// could not.
#[derive(Default)]
struct Trouble {
    why: Option<String>,
    told: bool,
}

impl Introspector {
    /// `ca`: the authorities of the issuer ([`crate::oidc::IssuerConfig::ca`]).
    pub fn new(config: IntrospectionConfig, ca: &[Vec<u8>]) -> Self {
        let https = config
            .endpoint
            .get(..8)
            .is_some_and(|h| h.eq_ignore_ascii_case("https://"));
        let agent = bicraft_env::authority::http_agent(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .https_only(https)
                .max_redirects(0)
                .proxy(None)
                .timeout_global(Some(TIMEOUT))
                .tls_config(crate::oidc::tls(ca))
                .user_agent(concat!("bicraft/", env!("CARGO_PKG_VERSION")))
                .build(),
        );
        Self {
            config,
            agent,
            cache: Mutex::new(HashMap::new()),
            trouble: Mutex::default(),
        }
    }

    /// The endpoint's answer for `token` (cached); `None` when it cannot be asked or answers
    /// something else than a JSON object with `active` (never cached).
    pub fn introspect(&self, token: &str) -> Option<Answer> {
        let key = digest(token);
        let now = Instant::now();
        if let Some(c) = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .filter(|c| c.until > now)
        {
            return Some(c.answer.clone());
        }
        let answer = self.ask(token);
        let why = answer.as_ref().err().cloned();
        {
            let mut t = self.trouble.lock().unwrap_or_else(|e| e.into_inner());
            if t.why != why {
                *t = Trouble { why, told: false };
            }
        }
        let answer = answer.ok()?;
        let mut secs = self.config.cache_secs.min(MAX_CACHE_SECS);
        if let Answer::Active(claims) = &answer
            && let Some(exp) = claims.get("exp").and_then(Value::as_i64)
        {
            let left = u64::try_from(exp.saturating_sub(now_secs())).unwrap_or(0);
            secs = secs.min(left);
        }
        if secs > 0 {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache.len() >= MAX_CACHED {
                cache.retain(|_, c| c.until > now);
            }
            if cache.len() >= MAX_CACHED
                && let Some(oldest) = cache.iter().min_by_key(|(_, c)| c.until).map(|(k, _)| *k)
            {
                cache.remove(&oldest);
            }
            cache.insert(
                key,
                Cached {
                    answer: answer.clone(),
                    until: now.checked_add(Duration::from_secs(secs)).unwrap_or(now),
                },
            );
        }
        Some(answer)
    }

    /// Why the endpoint cannot be asked, once for each new reason.
    pub fn take_trouble(&self) -> Option<String> {
        let mut t = self.trouble.lock().unwrap_or_else(|e| e.into_inner());
        if t.told {
            return None;
        }
        t.told = true;
        t.why.clone()
    }

    /// Answers held in the cache now (tests, metrics).
    pub fn cached(&self) -> usize {
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    fn ask(&self, token: &str) -> Result<Answer, String> {
        let c = &self.config;
        // client_secret_basic: each part form-encoded, then base64 (RFC 6749 §2.3.1)
        let secret = String::from_utf8_lossy(&c.client_secret.0);
        let pair = format!(
            "{}:{}",
            crate::signin::encode(&c.client_id),
            crate::signin::encode(&secret)
        );
        let basic = format!("Basic {}", base64_std(pair.as_bytes()));
        let body = crate::signin::form(&[("token", token), ("token_type_hint", "access_token")]);
        let resp = self
            .agent
            .post(&c.endpoint)
            .header("Authorization", &basic)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("Accept", "application/json")
            .send(body.as_bytes())
            // the address and the failure, never the token
            .map_err(|e| format!("{}: {e}", c.endpoint))?;
        if resp.status().as_u16() != 200 {
            return Err(format!("{} answered {}", c.endpoint, resp.status().as_u16()));
        }
        let bytes = resp
            .into_body()
            .into_with_config()
            .limit(MAX_ANSWER)
            .read_to_vec()
            .map_err(|e| format!("{}: {e}", c.endpoint))?;
        let Ok(Value::Object(o)) = serde_json::from_slice::<Value>(&bytes) else {
            return Err(format!("{} answered something else than JSON", c.endpoint));
        };
        match o.get("active") {
            Some(Value::Bool(true)) => Ok(Answer::Active(o)),
            Some(Value::Bool(false)) => Ok(Answer::Inactive),
            _ => Err(format!("{} does not say whether the token is active", c.endpoint)),
        }
    }
}

/// Standard base64 with padding (RFC 4648 §4), for the Basic credentials.
fn base64_std(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3).saturating_mul(4));
    for chunk in bytes.chunks(3) {
        let byte = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let n = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        for (i, shift) in [18u32, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                let idx = usize::try_from((n >> shift) & 63).unwrap_or(0);
                out.push(char::from(ALPHABET.get(idx).copied().unwrap_or(b'A')));
            } else {
                out.push('=');
            }
        }
    }
    out
}
