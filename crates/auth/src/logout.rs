//! OpenID Connect Back-Channel Logout 1.0: a provider tells the server that a session ended, by a
//! signed logout token (docs/server/auth.md, "A sign-out at the provider"). What came from that session
//! ends too: the browser logins made with its access tokens ([`Ended::ends`], asked by the
//! server that keeps them), and those tokens themselves before their `exp`.
//!
//! Role: check token (server)

use std::collections::VecDeque;
use std::sync::Mutex;

use serde_json::{Map, Value, json};

use crate::jwt::{self, JwtError};
use crate::oidc::now_secs;

/// The member of `events` that makes a token a logout token (§2.4).
const EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";
/// Ended sessions remembered per issuer at most (the oldest go first), and how long: an access
/// token that lives longer is accepted again.
const MAX_ENDED: usize = 4096;
const KEEP_SECS: i64 = 24 * 3600;
/// Longest `sub` or `sid` (bytes).
const MAX_ID: usize = 1024;

/// The session at its provider a caller's access token came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderSession {
    pub issuer: String,
    /// The token's `sub`, whatever claim names the identity.
    pub subject: Option<String>,
    /// The token's `sid`, when the provider writes it.
    pub session: Option<String>,
    /// The token's `iat` (Unix seconds; 0 when it has none: any logout of its subject is later).
    pub issued: i64,
}

impl ProviderSession {
    pub(crate) fn of(issuer: &str, claims: &Map<String, Value>) -> Self {
        Self {
            issuer: issuer.to_string(),
            subject: id(claims, "sub"),
            session: id(claims, "sid"),
            issued: claims.get("iat").and_then(Value::as_i64).unwrap_or(0),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({"issuer": self.issuer, "sub": self.subject, "sid": self.session, "iat": self.issued})
    }

    /// What [`ProviderSession::to_json`] wrote; `None` for anything else.
    pub fn from_json(v: &Value) -> Option<Self> {
        let o = v.as_object()?;
        Some(Self::of(o.get("issuer")?.as_str()?, o))
    }
}

fn id(claims: &Map<String, Value>, name: &str) -> Option<String> {
    claims
        .get(name)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= MAX_ID)
        .map(str::to_string)
}

/// What a logout token ends: one session, or every session of a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ended {
    issuer: String,
    subject: Option<String>,
    session: Option<String>,
    /// The logout token's `iat`: a later sign-in of the same person stays.
    at: i64,
}

impl Ended {
    /// Whether `s` ended: the session named, or, when either side names none, the person's
    /// sessions begun until then.
    pub fn ends(&self, s: &ProviderSession) -> bool {
        if self.issuer != s.issuer {
            return false;
        }
        match (&self.session, &s.session) {
            (Some(ended), Some(own)) => ended == own,
            _ => self.subject.is_some() && self.subject == s.subject && s.issued <= self.at,
        }
    }
}

/// Whether `claims` are a logout token's.
pub(crate) fn is_logout(claims: &Map<String, Value>) -> bool {
    claims.get("events").is_some_and(|e| e.get(EVENT).is_some())
}

/// The claims of a logout token whose signature, issuer and times hold (§2.6): it is for one of
/// `clients`, says a logout and nothing of an ID token, and names a session or a person.
pub(crate) fn check(
    issuer: &str,
    clients: &[String],
    claims: &Map<String, Value>,
) -> Result<Ended, JwtError> {
    if !jwt::audiences(claims)
        .iter()
        .any(|a| clients.iter().any(|c| c == a))
    {
        return Err(JwtError::WrongAudience);
    }
    let event = claims.get("events").and_then(|e| e.get(EVENT));
    if !event.is_some_and(Value::is_object) || claims.contains_key("nonce") {
        return Err(JwtError::NotLogout);
    }
    let at = claims
        .get("iat")
        .and_then(Value::as_i64)
        .ok_or(JwtError::NotLogout)?;
    let ended = Ended {
        issuer: issuer.to_string(),
        subject: id(claims, "sub"),
        session: id(claims, "sid"),
        at,
    };
    if ended.subject.is_none() && ended.session.is_none() {
        return Err(JwtError::NotLogout);
    }
    Ok(ended)
}

/// The sessions of one issuer that ended lately.
#[derive(Default)]
pub(crate) struct EndedList(Mutex<VecDeque<Ended>>);

impl EndedList {
    pub(crate) fn add(&self, e: Ended) {
        let mut list = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let old = now_secs().saturating_sub(KEEP_SECS);
        list.retain(|x| x.at > old && *x != e);
        while list.len() >= MAX_ENDED {
            list.pop_front();
        }
        list.push_back(e);
    }

    pub(crate) fn holds(&self, s: &ProviderSession) -> bool {
        let list = self.0.lock().unwrap_or_else(|p| p.into_inner());
        list.iter().any(|e| e.ends(s))
    }
}
