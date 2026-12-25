//! The token exchange of `GoogleBigQueryAad.Database`: a Microsoft Entra access token (a JWT)
//! traded for a Google access token at Google's Security Token Service, as RFC 8693 and Google's
//! workforce identity federation guide describe it (`POST https://sts.googleapis.com/v1/token`,
//! form-encoded, no `Authorization` header). The request is bounded (connection and request
//! timeouts, the answer's size), follows no redirect and uses no proxy; neither token appears in
//! a message. See docs/formats/bigquery.md, *Microsoft Entra ID sign-in*.
//!
//! Role: authenticate token

use std::time::{Duration, Instant};

use base64::Engine as _;
use bicraft_data::connect::{ConnectError, ConnectErrorKind};
use serde_json::{Value, json};

use crate::Token;

/// RFC 8693's grant type.
pub const GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:token-exchange";
/// The token asked for: an OAuth access token.
pub const REQUESTED_TOKEN_TYPE: &str = "urn:ietf:params:oauth:token-type:access_token";
/// The Entra access token's type: a JWT (Google's STS reads it as an OIDC token).
pub const SUBJECT_TOKEN_TYPE: &str = "urn:ietf:params:oauth:token-type:jwt";
/// The scope of the Google token: BigQuery's REST API takes `cloud-platform`.
pub const SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";

/// Largest answer read from the STS (bytes; Google's token is at most 12 KB).
const MAX_ANSWER: u64 = 64 << 10;
/// Longest Google token accepted (characters).
const MAX_TOKEN: usize = 16 << 10;

/// Microsoft Learn's default audience for a tenant: the workforce pool `powerquery-<tenant>` and
/// its provider `azuread`.
pub fn default_audience(tenant: &str) -> String {
    format!("//iam.googleapis.com/locations/global/workforcePools/powerquery-{tenant}/providers/azuread")
}

/// The tenant id (`tid` claim) of an Entra token's payload, unverified (Google's STS verifies
/// the token); `None` when the token is no JWT or names no plain tenant id.
pub fn tenant(entra: &str) -> Option<String> {
    let payload = entra.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    let claims: Value = serde_json::from_slice(&bytes).ok()?;
    let tid = claims.get("tid")?.as_str()?;
    (!tid.is_empty() && tid.len() <= 64 && tid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .then(|| tid.to_string())
}

/// An audience as the options give it: text starting with `//iam.googleapis.com/`.
pub fn audience(text: &str) -> Result<String, String> {
    let t = text.trim();
    if !t.starts_with("//iam.googleapis.com/")
        || t.len() > 1024
        || t.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(format!(
            "{}: BYOID_AudienceUri must be a workforce pool provider's audience, \
             //iam.googleapis.com/locations/global/workforcePools/<pool>/providers/<provider>",
            crate::FUNCTION_AAD
        ));
    }
    Ok(t.to_string())
}

/// A form value, percent-encoded.
fn form(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The form body of the exchange.
pub fn body(audience: &str, billing: &str, entra: &str) -> String {
    let options = json!({ "userProject": billing }).to_string();
    [
        ("grant_type", GRANT_TYPE),
        ("audience", audience),
        ("scope", SCOPE),
        ("requested_token_type", REQUESTED_TOKEN_TYPE),
        ("subject_token_type", SUBJECT_TOKEN_TYPE),
        ("subject_token", entra),
        ("options", options.as_str()),
    ]
    .iter()
    .map(|(k, v)| format!("{k}={}", form(v)))
    .collect::<Vec<_>>()
    .join("&")
}

/// A Google token from the STS, with when it should be exchanged again.
pub(crate) struct Exchanged {
    pub token: Token,
    pub renew_at: Option<Instant>,
}

/// The exchange's settings.
pub(crate) struct Exchange {
    pub url: String,
    pub audience: Option<String>,
    pub billing: String,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
}

fn credentials(message: String) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Credentials, message)
}

/// Text with both tokens hidden, at most 300 characters.
fn clean(text: &str, secrets: &[&str]) -> String {
    let mut t: String = text.chars().take(300).collect();
    for s in secrets {
        t = bicraft_data::remote_sql::redact(t, Some(s));
    }
    t
}

impl Exchange {
    /// Trades `entra` for a Google access token.
    pub(crate) fn run(&self, entra: &Token) -> Result<Exchanged, ConnectError> {
        let audience = match &self.audience {
            Some(a) => a.clone(),
            None => default_audience(&tenant(entra.text()).ok_or_else(|| {
                credentials(format!(
                    "{}: the Microsoft Entra token names no tenant (tid) to build the default audience from; \
                     set BYOID_AudienceUri",
                    crate::FUNCTION_AAD
                ))
            })?),
        };
        let https = self.url.to_ascii_lowercase().starts_with("https://");
        let agent = bicraft_data::reach::http_agent(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .https_only(https)
                .max_redirects(0)
                .proxy(None)
                .timeout_connect(Some(self.connect_timeout))
                .timeout_global(Some(self.request_timeout))
                .user_agent(concat!("bicraft/", env!("CARGO_PKG_VERSION")))
                .build(),
        );
        let started = Instant::now();
        let secrets = [entra.text()];
        let failed = |e: ureq::Error| {
            ConnectError::new(
                ConnectErrorKind::Network,
                clean(
                    &format!(
                        "BigQuery: the token exchange at Google's Security Token Service ({}) failed: {e}",
                        self.url
                    ),
                    &secrets,
                ),
            )
        };
        let resp = agent
            .post(&self.url)
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send(body(&audience, &self.billing, entra.text()))
            .map_err(failed)?;
        let status = resp.status().as_u16();
        let bytes = resp
            .into_body()
            .into_with_config()
            .limit(MAX_ANSWER)
            .read_to_vec()
            .map_err(failed)?;
        let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let field = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
        if !(200..300).contains(&status) {
            let (error, about) = (field("error"), field("error_description"));
            let why = match (error.is_empty(), about.is_empty()) {
                (false, false) => format!("{error}: {about}"),
                (false, true) => error.to_string(),
                _ => format!("HTTP {status}"),
            };
            let message = clean(
                &format!(
                    "BigQuery: Google's Security Token Service refused the Microsoft Entra token for {audience} ({why})"
                ),
                &secrets,
            );
            return Err(if matches!(status, 400 | 401 | 403) {
                credentials(message)
            } else {
                ConnectError::new(ConnectErrorKind::Network, message)
            });
        }
        let text = field("access_token");
        let bearer = v
            .get("token_type")
            .and_then(Value::as_str)
            .is_none_or(|t| t.eq_ignore_ascii_case("bearer"));
        if text.trim().is_empty() || text.len() > MAX_TOKEN || text.chars().any(char::is_control) || !bearer {
            return Err(credentials(
                "BigQuery: Google's Security Token Service gave no usable access token".into(),
            ));
        }
        let token =
            Token::new(text).ok_or_else(|| credentials("BigQuery: an empty Google access token".into()))?;
        // renewed a minute before it expires, as `expires_in` says
        let renew_at = v
            .get("expires_in")
            .and_then(Value::as_u64)
            .map(|s| started + Duration::from_secs(s.saturating_sub(60).min(86_400)));
        Ok(Exchanged { token, renew_at })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tenant_and_audience() {
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"tid":"72f9-ab"}"#);
        assert_eq!(tenant(&format!("h.{payload}.s")).as_deref(), Some("72f9-ab"));
        let odd = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"tid":"a/b"}"#);
        assert!(tenant(&format!("h.{odd}.s")).is_none());
        assert!(tenant("not-a-jwt").is_none());
        assert!(audience("//iam.googleapis.com/locations/global/workforcePools/p/providers/x").is_ok());
        assert!(audience("https://evil.example/").is_err());
    }
}
