//! S3's REST API over HTTPS: GET requests signed with AWS Signature Version 4
//! ([`bicraft_sigv4`]): the `host`, `x-amz-date` and `x-amz-content-sha256` headers (the empty
//! payload's hash, as S3 requires the header) and, for temporary credentials, the session token
//! in `x-amz-security-token`, all signed, for service `s3` in the target's region.
//!
//! Every exchange is bounded: one deadline from the connection to the last byte of the body (the
//! request timeout) and the body's bytes. No proxy, no redirect (a bucket in another region
//! answers 301 or 400, shown with the region S3 names): requests go to the host the query names
//! and nowhere else. The secret access key and the session token appear in no message, log or
//! error.
//!
//! Role: connect connector

use std::io::Read;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};
use bicraft_sigv4::{AccessKey, EMPTY_SHA256, Request, Scope};

use crate::{Endpoint, Settings, answer};

/// The product name errors start with.
pub(crate) const PRODUCT: &str = "Amazon S3";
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

    /// GETs `path` (URI-encoded, [`crate::Target::path`]) on `endpoint` with the query parameters
    /// `query` (decoded), signed with `key`, reading at most `max_bytes` of the body; `shown`
    /// names the resource in errors.
    pub(crate) fn get(
        &self,
        key: &AccessKey,
        endpoint: &Endpoint,
        path: &str,
        query: &[(&str, &str)],
        max_bytes: u64,
        shown: &str,
    ) -> Result<Vec<u8>, ConnectError> {
        let path = if path.is_empty() { "/" } else { path };
        let canonical_query = bicraft_sigv4::canonical_query(query);
        let mut url = format!("{}{path}", endpoint.origin());
        if !canonical_query.is_empty() {
            url.push('?');
            url.push_str(&canonical_query);
        }
        let date = jiff::Timestamp::now().strftime("%Y%m%dT%H%M%SZ").to_string();
        let host = endpoint.authority();
        let mut headers: Vec<(&str, &str)> = vec![
            ("host", &host),
            ("x-amz-content-sha256", EMPTY_SHA256),
            ("x-amz-date", &date),
        ];
        if let Some(t) = key.session_token() {
            headers.push(("x-amz-security-token", t));
        }
        let scope = Scope {
            date_time: &date,
            region: &endpoint.region,
            service: "s3",
        };
        let signed = bicraft_sigv4::sign(
            key,
            &scope,
            &Request {
                method: "GET",
                path,
                query,
                headers: &headers,
                payload_hash: EMPTY_SHA256,
            },
        )
        .map_err(|m| ConnectError::new(ConnectErrorKind::Credentials, format!("{PRODUCT}: {m}")))?;
        let mut req = self
            .agent
            .get(&url)
            .header("x-amz-content-sha256", EMPTY_SHA256)
            .header("x-amz-date", &date)
            .header("Authorization", &signed.authorization);
        if let Some(t) = key.session_token() {
            req = req.header("x-amz-security-token", t);
        }
        let scrub = |mut e: ConnectError| {
            e.message = key.scrub(&e.message);
            e
        };
        let resp = req
            .call()
            .map_err(|e| {
                if matches!(e, ureq::Error::Timeout(_)) {
                    net(format!(
                        "{PRODUCT}: the request did not finish within {} s",
                        self.timeout.as_secs()
                    ))
                } else {
                    net(format!(
                        "{PRODUCT}: the request to {} failed: {}",
                        endpoint.origin(),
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
            return Err(scrub(failed(status, &text, shown)));
        }
        if length.is_some_and(|l| l > max_bytes) {
            return Err(too_large(max_bytes, shown));
        }
        let mut bytes = Vec::new();
        let r = body.into_with_config().limit(u64::MAX).reader();
        r.take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| scrub(net(format!("{PRODUCT}: reading the answer failed: {e}"))))?;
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

/// The error of an HTTP error status: a refused credential, a bucket in another region, a missing
/// item (a catchable `DataSource.Error`), or another failure of the service.
fn failed(status: u16, body: &[u8], shown: &str) -> ConnectError {
    let e = answer::read_error(body).unwrap_or_default();
    let detail = match (e.code.is_empty(), e.message.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!(": {}", e.code),
        (true, false) => format!(": {}", e.message),
        (false, false) => format!(": {}: {}", e.code, e.message),
    };
    let text = format!("{PRODUCT}: {shown} answered HTTP {status}{detail}");
    let elsewhere = matches!(
        e.code.as_str(),
        "PermanentRedirect" | "AuthorizationHeaderMalformed" | "IllegalLocationConstraintException"
    ) || matches!(status, 301 | 307);
    if elsewhere {
        let place = match (&e.region, &e.endpoint) {
            (Some(r), _) => format!(" (S3 names the region {r})"),
            (None, Some(h)) => format!(" (S3 names the endpoint {h})"),
            (None, None) => String::new(),
        };
        return ConnectError::new(
            ConnectErrorKind::DataSource,
            format!(
                "{text}. The bucket is in another region{place}: give its regional URL, \
                 https://<bucket>.s3.<region>.amazonaws.com"
            ),
        );
    }
    match status {
        401 | 403 => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{text}. Set the access key in Data source settings (source.credentials {{kind: amazons3, url?, \
                 access_key_id, secret_access_key, session_token?}})"
            ),
        ),
        400 | 404 | 409 | 412 | 416 => ConnectError::new(ConnectErrorKind::DataSource, text),
        _ => net(text),
    }
}
