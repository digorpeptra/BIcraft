//! The Delta Sharing REST protocol over HTTPS: GET and POST requests to the sharing server with
//! the bearer token in `Authorization: Bearer …`, and plain GET requests of the pre-signed file
//! URLs a table's query gives, which carry their own authorization and never receive the token.
//!
//! Every exchange is bounded: one deadline from the connection to the last byte of the body (the
//! request timeout) and the body's bytes. No proxy, no redirect: requests go to the server the
//! query names and to the file URLs it answers with, nowhere else. The token appears in no
//! message, log or error ([`crate::Token::scrub`]).
//!
//! Role: connect connector

use std::io::Read;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};

use crate::{Settings, Token, answer};

/// The product name errors start with.
pub(crate) const PRODUCT: &str = "Delta Sharing";
/// Most bytes of an error body read.
const ERROR_BYTES: u64 = 64 << 10;
/// The response header that names the format of a table's answer.
const CAPABILITIES: &str = "delta-sharing-capabilities";

pub(crate) fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

pub(crate) fn limit(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Limit, message.into())
}

/// A body read, with the format the server says it answered in.
pub(crate) struct Body {
    pub bytes: Vec<u8>,
    /// The `delta-sharing-capabilities` response header, when sent.
    pub capabilities: Option<String>,
}

/// The HTTP(S) agent of a call's requests.
#[derive(Debug)]
pub(crate) struct Client {
    agent: ureq::Agent,
    timeout: Duration,
}

/// A request's body: none (GET) or JSON (POST).
enum Send<'a> {
    Get,
    Json(&'a [u8]),
}

impl Client {
    pub(crate) fn new(settings: &Settings) -> Self {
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
                .https_only(settings.encrypt)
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
            timeout: settings.request_timeout,
        }
    }

    /// GETs `url` on the sharing server with `token`, at most `max_bytes` of the body.
    pub(crate) fn get(
        &self,
        token: &Token,
        url: &str,
        max_bytes: u64,
        shown: &str,
    ) -> Result<Body, ConnectError> {
        self.call(Some(token), url, Send::Get, max_bytes, shown)
    }

    /// POSTs the JSON `body` to `url` on the sharing server with `token`.
    pub(crate) fn post(
        &self,
        token: &Token,
        url: &str,
        body: &[u8],
        max_bytes: u64,
        shown: &str,
    ) -> Result<Body, ConnectError> {
        self.call(Some(token), url, Send::Json(body), max_bytes, shown)
    }

    /// GETs a pre-signed file URL, without the token.
    pub(crate) fn file(&self, url: &str, max_bytes: u64, shown: &str) -> Result<Vec<u8>, ConnectError> {
        self.call(None, url, Send::Get, max_bytes, shown).map(|b| b.bytes)
    }

    fn call(
        &self,
        token: Option<&Token>,
        url: &str,
        send: Send<'_>,
        max_bytes: u64,
        shown: &str,
    ) -> Result<Body, ConnectError> {
        let scrub = |mut e: ConnectError| {
            if let Some(t) = token {
                e.message = t.scrub(&e.message);
            }
            e
        };
        let bearer = token.map(|t| format!("Bearer {}", t.secret()));
        let result = match send {
            Send::Get => {
                let mut req = self.agent.get(url);
                if let Some(b) = &bearer {
                    req = req.header("Authorization", b);
                }
                req.call()
            }
            Send::Json(body) => {
                let mut req = self
                    .agent
                    .post(url)
                    .header("Content-Type", "application/json; charset=utf-8");
                if let Some(b) = &bearer {
                    req = req.header("Authorization", b);
                }
                req.send(body)
            }
        };
        let resp = result
            .map_err(|e| {
                if matches!(e, ureq::Error::Timeout(_)) {
                    net(format!(
                        "{PRODUCT}: the request did not finish within {} s",
                        self.timeout.as_secs()
                    ))
                } else {
                    net(format!(
                        "{PRODUCT}: the request for {shown} failed: {}",
                        e.to_string().chars().take(300).collect::<String>()
                    ))
                }
            })
            .map_err(scrub)?;
        let status = resp.status().as_u16();
        let header = |name: &str| {
            resp.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let length = header("content-length").and_then(|l| l.trim().parse::<u64>().ok());
        let capabilities = header(CAPABILITIES).map(|c| c.chars().take(300).collect());
        let body = resp.into_body();
        if !(200..300).contains(&status) {
            let mut text = Vec::new();
            let mut r = body.into_with_config().limit(ERROR_BYTES).reader();
            let _ = r.read_to_end(&mut text);
            return Err(scrub(failed(status, &text, shown, token.is_some())));
        }
        if length.is_some_and(|l| l > max_bytes) {
            return Err(too_large(max_bytes, shown));
        }
        let mut bytes = Vec::new();
        let r = body.into_with_config().limit(u64::MAX).reader();
        r.take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| {
                scrub(net(format!(
                    "{PRODUCT}: reading the answer for {shown} failed: {e}"
                )))
            })?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
            return Err(too_large(max_bytes, shown));
        }
        Ok(Body { bytes, capabilities })
    }
}

fn too_large(max: u64, shown: &str) -> ConnectError {
    limit(format!(
        "{PRODUCT}: the answer for {shown} is larger than {max} bytes"
    ))
}

/// The error of an HTTP error status: a refused token (from the sharing server; a pre-signed URL
/// that expired or was refused is a failure of the file), a missing share, schema or table (a
/// catchable `DataSource.Error`), or another failure of the service.
fn failed(status: u16, body: &[u8], shown: &str, server: bool) -> ConnectError {
    let e = answer::read_error(body).unwrap_or_default();
    let detail = match (e.code.is_empty(), e.message.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!(": {}", e.code),
        (true, false) => format!(": {}", e.message),
        (false, false) => format!(": {}: {}", e.code, e.message),
    };
    let text = format!("{PRODUCT}: {shown} answered HTTP {status}{detail}");
    match status {
        401 | 403 if server => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{text}. Set the server's bearer token in Data source settings (source.credentials {{kind: \
                 deltasharing, url, token}})"
            ),
        ),
        400 | 404 => ConnectError::new(ConnectErrorKind::DataSource, text),
        _ => net(text),
    }
}
