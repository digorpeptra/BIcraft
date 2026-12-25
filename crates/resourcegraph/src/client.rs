//! Azure Resource Manager over HTTPS: Resource Graph's endpoint, one `POST
//! /providers/Microsoft.ResourceGraph/resources?api-version=…` per page with a JSON body
//! ([`crate::request_body`]), and Cost Management's Microsoft.Consumption lists, one `GET` per
//! page ([`crate::cost`]); a Microsoft Entra bearer token.
//!
//! Every exchange is bounded: one deadline from the connection to the last byte of the body
//! (the request timeout) and the body's bytes. No proxy, no redirect: requests go to the
//! endpoint of the settings and nowhere else. A throttled answer (HTTP 429) is reported with the
//! wait the service names (`Retry-After` in seconds, else `x-ms-user-quota-resets-after` as
//! `hh:mm:ss`, Learn's *Guidance for throttled requests*, else Cost Management's
//! `x-ms-ratelimit-microsoft.costmanagement-qpu-retry-after` in seconds), so the caller can retry
//! ([`bicraft_data::retry`]). The token
//! appears in no message, log or error.
//!
//! Role: connect connector

use std::io::Read;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};

use crate::{Endpoint, Settings, Token, answer};

/// The product name Resource Graph's errors start with.
pub(crate) const PRODUCT: &str = "Azure Resource Graph";
/// The product name Cost Management's errors start with.
pub(crate) const COST_PRODUCT: &str = "Azure Cost Management";
/// Most bytes of an error body read.
const ERROR_BYTES: u64 = 64 << 10;

pub(crate) fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

pub(crate) fn limit(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Limit, message.into())
}

/// What one request gave.
pub(crate) enum Outcome {
    /// The body of a successful answer.
    Done(Vec<u8>),
    /// HTTP 429: the wait the service named (if any) and the error to report when the caller
    /// does not retry.
    Throttled {
        wait: Option<Duration>,
        error: ConnectError,
    },
}

/// The endpoint and how it is reached.
#[derive(Debug)]
pub(crate) struct Client {
    agent: ureq::Agent,
    url: String,
    timeout: Duration,
    /// What errors name.
    product: &'static str,
}

/// `hh:mm:ss` (Learn's `x-ms-user-quota-resets-after`), or whole seconds (`Retry-After`).
pub(crate) fn wait_of(text: &str) -> Option<Duration> {
    let t = text.trim();
    if let Ok(s) = t.parse::<u64>() {
        return Some(Duration::from_secs(s));
    }
    let mut secs: u64 = 0;
    let mut parts = 0;
    for p in t.split(':') {
        let n: u64 = p.trim().parse().ok()?;
        secs = secs.checked_mul(60)?.checked_add(n)?;
        parts += 1;
    }
    (parts == 3).then(|| Duration::from_secs(secs))
}

impl Client {
    pub(crate) fn new(e: &Endpoint, settings: &Settings) -> Self {
        let mut tls_config = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .disable_verification(settings.trust_server_certificate);
        if !settings.extra_roots.is_empty() {
            let certs: Vec<ureq::tls::Certificate<'static>> = settings
                .extra_roots
                .iter()
                .map(|der| ureq::tls::Certificate::from_der(der).to_owned())
                .collect();
            tls_config = tls_config.root_certs(ureq::tls::RootCerts::new_with_certs(&certs));
        }
        let agent = bicraft_data::reach::http_agent(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .https_only(e.tls)
                .max_redirects(0)
                .proxy(None)
                .timeout_connect(Some(settings.connect_timeout))
                .timeout_global(Some(settings.request_timeout))
                .tls_config(tls_config.build())
                .user_agent(concat!("bicraft/", env!("CARGO_PKG_VERSION")))
                .build(),
        );
        Self {
            agent,
            url: format!(
                "{}/providers/Microsoft.ResourceGraph/resources?api-version={}",
                e.base(),
                crate::API_VERSION
            ),
            timeout: settings.request_timeout,
            product: PRODUCT,
        }
    }

    /// The same client naming `product` in its errors.
    pub(crate) fn named(self, product: &'static str) -> Self {
        Self { product, ..self }
    }

    /// Sends one page's request, reading at most `max_bytes` of the answer's body.
    pub(crate) fn send(&self, token: &Token, body: &[u8], max_bytes: u64) -> Result<Outcome, ConnectError> {
        let auth = format!("Bearer {}", token.text());
        let sent = self
            .agent
            .post(&self.url)
            .header("Authorization", auth.as_str())
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .send(body);
        self.answer(sent, max_bytes)
    }

    /// Sends a `GET` of `url` (on the endpoint), reading at most `max_bytes` of the answer's
    /// body; an answer without content (HTTP 204) is an empty body.
    pub(crate) fn get(&self, token: &Token, url: &str, max_bytes: u64) -> Result<Outcome, ConnectError> {
        let auth = format!("Bearer {}", token.text());
        let sent = self
            .agent
            .get(url)
            .header("Authorization", auth.as_str())
            .header("Accept", "application/json")
            .call();
        self.answer(sent, max_bytes)
    }

    fn answer(
        &self,
        sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
        max_bytes: u64,
    ) -> Result<Outcome, ConnectError> {
        let product = self.product;
        let resp = sent.map_err(|e| {
            if matches!(e, ureq::Error::Timeout(_)) {
                net(format!(
                    "{product}: the request did not finish within {} s",
                    self.timeout.as_secs()
                ))
            } else {
                net(format!(
                    "{product}: the request failed: {}",
                    e.to_string().chars().take(300).collect::<String>()
                ))
            }
        })?;
        let status = resp.status().as_u16();
        let header = |n: &str| {
            resp.headers()
                .get(n)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let length = header("content-length").and_then(|l| l.trim().parse::<u64>().ok());
        let resets = header("x-ms-user-quota-resets-after");
        let wait = header("retry-after")
            .as_deref()
            .and_then(wait_of)
            .or_else(|| resets.as_deref().and_then(wait_of))
            .or_else(|| {
                header("x-ms-ratelimit-microsoft.costmanagement-qpu-retry-after")
                    .as_deref()
                    .and_then(wait_of)
            });
        let body = resp.into_body();
        if !(200..300).contains(&status) {
            let mut text = Vec::new();
            let mut rd = body.into_with_config().limit(ERROR_BYTES).reader();
            let _ = rd.read_to_end(&mut text);
            let error = failed(product, status, &text, resets.as_deref(), wait);
            return if status == 429 {
                Ok(Outcome::Throttled { wait, error })
            } else {
                Err(error)
            };
        }
        if length.is_some_and(|l| l > max_bytes) {
            return Err(too_large(product, max_bytes));
        }
        let mut bytes = Vec::new();
        let rd = body.into_with_config().limit(u64::MAX).reader();
        rd.take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| net(format!("{product}: reading the answer failed: {e}")))?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
            return Err(too_large(product, max_bytes));
        }
        Ok(Outcome::Done(bytes))
    }
}

fn too_large(product: &str, max: u64) -> ConnectError {
    limit(format!(
        "{product}: a page of the answer is larger than {max} bytes"
    ))
}

/// The error of an HTTP error status: a refused or missing token, a refused query or scope (a
/// catchable `DataSource.Error`), throttling (with Resource Graph's quota reset, else the wait
/// the service names), or another failure of the service.
fn failed(
    product: &str,
    status: u16,
    body: &[u8],
    resets: Option<&str>,
    wait: Option<Duration>,
) -> ConnectError {
    let detail = answer::read_error(body)
        .map(|d| format!(": {d}"))
        .unwrap_or_default();
    let text = format!("{product}: the service answered HTTP {status}{detail}");
    match status {
        401 | 403 => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{text}. Sign in with an organizational account that can read the scope's data \
                 (source.sign_in {{kind: resourcegraph}}), or enter an access token for Azure Resource Manager \
                 (source.credentials {{kind: resourcegraph, token}})"
            ),
        ),
        400 | 404 | 409 | 422 => ConnectError::new(ConnectErrorKind::DataSource, text),
        429 if product == PRODUCT => net(format!(
            "{text} (the account's Resource Graph quota is used up{}; try again later)",
            resets
                .map(|r| format!(", it resets after {}", r.chars().take(20).collect::<String>()))
                .unwrap_or_default()
        )),
        429 => net(format!(
            "{text} (the service throttled the requests{}; try again later)",
            wait.map(|w| format!(", it asked to wait {} s", w.as_secs()))
                .unwrap_or_default()
        )),
        _ => net(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits() {
        assert_eq!(wait_of("00:00:03"), Some(Duration::from_secs(3)));
        assert_eq!(wait_of("01:02:03"), Some(Duration::from_secs(3723)));
        assert_eq!(wait_of("7"), Some(Duration::from_secs(7)));
        for bad in ["", "1:2", "a:b:c", "1:2:3:4", "99999999999999999999:0:0"] {
            assert_eq!(wait_of(bad), None, "{bad}");
        }
    }
}
