//! The FHIR RESTful API over HTTPS (HL7 FHIR R4, `http.html`): GET requests to the server, asking
//! for JSON (`Accept: application/fhir+json`), with `Authorization: Bearer …` when the server is
//! signed in to with a token.
//!
//! Every exchange is bounded: one deadline from the connection to the last byte of the body (the
//! request timeout) and the body's bytes. No proxy, no redirect: requests go only to the URLs
//! the connector builds on the server's base and to the `next` links it checked are on that base.
//! The token appears in no message, log or error ([`crate::Token::scrub`]).
//!
//! Role: connect connector

use std::io::Read;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};

use crate::{Credential, Settings, bundle};

/// The product name errors start with.
pub(crate) const PRODUCT: &str = "FHIR";
/// Most bytes of an error body read.
const ERROR_BYTES: u64 = 64 << 10;

pub(crate) fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

pub(crate) fn limit(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Limit, message.into())
}

/// The HTTP(S) agent of a call's requests.
#[derive(Debug)]
pub(crate) struct Client {
    agent: ureq::Agent,
    timeout: Duration,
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

    /// GETs `url` signed in with `credential`, at most `max_bytes` of the body.
    pub(crate) fn get(
        &self,
        credential: &Credential,
        url: &str,
        max_bytes: u64,
        shown: &str,
    ) -> Result<Vec<u8>, ConnectError> {
        let scrub = |mut e: ConnectError| {
            if let Credential::Bearer(t) = credential {
                e.message = t.scrub(&e.message);
            }
            e
        };
        let mut req = self.agent.get(url).header("Accept", "application/fhir+json");
        if let Credential::Bearer(t) = credential {
            req = req.header("Authorization", &format!("Bearer {}", t.secret()));
        }
        let resp = req
            .call()
            .map_err(|e| {
                if matches!(e, ureq::Error::Timeout(_)) {
                    net(format!(
                        "{PRODUCT}: the request for {shown} did not finish within {} s",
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
        let length = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|l| l.trim().parse::<u64>().ok());
        let body = resp.into_body();
        if !(200..300).contains(&status) {
            let mut text = Vec::new();
            let mut r = body.into_with_config().limit(ERROR_BYTES).reader();
            let _ = r.read_to_end(&mut text);
            let signed_in = matches!(credential, Credential::Bearer(_));
            return Err(scrub(failed(status, &text, shown, signed_in)));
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
        Ok(bytes)
    }
}

fn too_large(max: u64, shown: &str) -> ConnectError {
    limit(format!(
        "{PRODUCT}: the answer for {shown} is larger than {max} bytes"
    ))
}

/// The error of an HTTP error status: a refused sign-in, a search the server refused or a missing
/// resource type (a catchable `DataSource.Error`), or another failure of the server.
fn failed(status: u16, body: &[u8], shown: &str, signed_in: bool) -> ConnectError {
    let detail = bundle::read_outcome(body)
        .map(|t| format!(": {t}"))
        .unwrap_or_default();
    let text = format!("{PRODUCT}: {shown} answered HTTP {status}{detail}");
    match status {
        401 | 403 => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{text}. {} (source.credentials {{kind: fhir, url, authentication: organizational, token}})",
                if signed_in {
                    "The server refused the organizational account's token: enter a new one in Data source settings"
                } else {
                    "The server asks for an organizational account: enter its token in Data source settings"
                }
            ),
        ),
        400 | 404 | 410 | 422 => ConnectError::new(ConnectErrorKind::DataSource, text),
        _ => net(text),
    }
}
