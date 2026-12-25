//! Athena's API over HTTPS: AWS's JSON 1.1 protocol, each operation a `POST /` of a JSON body
//! with `Content-Type: application/x-amz-json-1.1` and `X-Amz-Target: AmazonAthena.<Operation>`,
//! signed with AWS Signature Version 4 ([`bicraft_sigv4`]) for service `athena` in the DSN's
//! region: the `content-type`, `host`, `x-amz-date`, `x-amz-target` and, for temporary
//! credentials, `x-amz-security-token` headers, and the body's SHA-256.
//!
//! Every exchange is bounded: one deadline from the connection to the last byte of the answer
//! (the request timeout) and the answer's bytes. No proxy, no redirect. The secret access key and
//! the session token appear in no message, log or error.
//!
//! Role: connect connector

use std::io::Read;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};
use bicraft_sigv4::{AccessKey, Request, Scope};
use serde_json::Value;

use crate::{Settings, answer};

/// The product name errors start with.
pub(crate) const PRODUCT: &str = "Amazon Athena";
/// The JSON 1.1 content type.
const CONTENT_TYPE: &str = "application/x-amz-json-1.1";
/// Most bytes of an error body read.
const ERROR_BYTES: u64 = 64 << 10;

pub(crate) fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

pub(crate) fn limit(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Limit, message.into())
}

/// Where requests go: `https://athena.<region>.amazonaws.com`, or the DSN's `EndpointOverride`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub tls: bool,
    /// The host in lower case (an IPv6 address without brackets).
    pub host: String,
    pub port: u16,
}

impl Endpoint {
    /// The `Host` header: the host, and the port when it is not the scheme's.
    pub fn authority(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == if self.tls { 443 } else { 80 } {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }

    pub fn origin(&self) -> String {
        format!(
            "{}://{}",
            if self.tls { "https" } else { "http" },
            self.authority()
        )
    }

    /// The region's endpoint, `athena.<region>.amazonaws.com` over HTTPS.
    pub fn regional(region: &str) -> Self {
        Self {
            tls: true,
            host: format!("athena.{region}.amazonaws.com"),
            port: 443,
        }
    }

    /// An endpoint URL, `https://host[:port][/]` (`http://` when plain HTTP is allowed).
    pub fn parse(text: &str) -> Result<Self, String> {
        let t = text.trim();
        let lower = t.to_ascii_lowercase();
        let bad = || {
            format!(
                "`{}` is not an Athena endpoint (https://host[:port])",
                t.chars().take(80).collect::<String>()
            )
        };
        let (tls, rest) = if lower.starts_with("https://") {
            (true, t.get(8..).unwrap_or(""))
        } else if lower.starts_with("http://") {
            (false, t.get(7..).unwrap_or(""))
        } else {
            return Err(bad());
        };
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        if rest.is_empty() || rest.contains(['/', '?', '#', '@']) {
            return Err(bad());
        }
        let (host, port) = bicraft_data::wire::host_port(rest, PRODUCT, if tls { 443 } else { 80 })?;
        Ok(Self {
            tls,
            host: host.to_ascii_lowercase(),
            port,
        })
    }
}

/// The HTTP(S) agent of a call's requests.
#[derive(Debug)]
pub(crate) struct Client {
    agent: ureq::Agent,
    timeout: Duration,
    endpoint: Endpoint,
    region: String,
}

impl Client {
    pub(crate) fn new(settings: &Settings, endpoint: Endpoint, region: &str) -> Self {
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
            endpoint,
            region: region.to_string(),
        }
    }

    /// Runs the operation `op` (`ListDatabases`) with the JSON `body`, signed with `key`: the
    /// answer's bytes, at most `max_bytes`.
    pub(crate) fn call(
        &self,
        key: &AccessKey,
        op: &str,
        body: &Value,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ConnectError> {
        let payload = body.to_string();
        let date = jiff::Timestamp::now().strftime("%Y%m%dT%H%M%SZ").to_string();
        let host = self.endpoint.authority();
        let target = format!("AmazonAthena.{op}");
        let mut headers: Vec<(&str, &str)> = vec![
            ("content-type", CONTENT_TYPE),
            ("host", &host),
            ("x-amz-date", &date),
            ("x-amz-target", &target),
        ];
        if let Some(t) = key.session_token() {
            headers.push(("x-amz-security-token", t));
        }
        let scope = Scope {
            date_time: &date,
            region: &self.region,
            service: "athena",
        };
        let payload_hash = bicraft_sigv4::sha256_hex(payload.as_bytes());
        let signed = bicraft_sigv4::sign(
            key,
            &scope,
            &Request {
                method: "POST",
                path: "/",
                query: &[],
                headers: &headers,
                payload_hash: &payload_hash,
            },
        )
        .map_err(|m| ConnectError::new(ConnectErrorKind::Credentials, format!("{PRODUCT}: {m}")))?;
        let mut req = self
            .agent
            .post(format!("{}/", self.endpoint.origin()))
            .header("Content-Type", CONTENT_TYPE)
            .header("X-Amz-Date", &date)
            .header("X-Amz-Target", &target)
            .header("Authorization", &signed.authorization);
        if let Some(t) = key.session_token() {
            req = req.header("X-Amz-Security-Token", t);
        }
        let scrub = |mut e: ConnectError| {
            e.message = key.scrub(&e.message);
            e
        };
        let resp = req
            .send(payload.as_bytes())
            .map_err(|e| {
                if matches!(e, ureq::Error::Timeout(_)) {
                    net(format!(
                        "{PRODUCT}: the request did not finish within {} s",
                        self.timeout.as_secs()
                    ))
                } else {
                    net(format!(
                        "{PRODUCT}: the request to {} failed: {}",
                        self.endpoint.origin(),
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
            return Err(scrub(failed(status, &text, op)));
        }
        if length.is_some_and(|l| l > max_bytes) {
            return Err(too_large(max_bytes, op));
        }
        let mut bytes = Vec::new();
        let r = body.into_with_config().limit(u64::MAX).reader();
        r.take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| scrub(net(format!("{PRODUCT}: reading the answer failed: {e}"))))?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
            return Err(too_large(max_bytes, op));
        }
        Ok(bytes)
    }
}

fn too_large(max: u64, op: &str) -> ConnectError {
    limit(format!(
        "{PRODUCT}: the answer of {op} is larger than {max} bytes"
    ))
}

/// The error of an HTTP error status: a refused credential, a refused request (a catchable
/// `DataSource.Error`), or another failure of the service.
fn failed(status: u16, body: &[u8], op: &str) -> ConnectError {
    let e = answer::read_error(body);
    let detail = match (e.kind.is_empty(), e.message.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!(": {}", e.kind),
        (true, false) => format!(": {}", e.message),
        (false, false) => format!(": {}: {}", e.kind, e.message),
    };
    let text = format!("{PRODUCT}: {op} answered HTTP {status}{detail}");
    let refused_key = matches!(
        e.kind.as_str(),
        "UnrecognizedClientException"
            | "InvalidSignatureException"
            | "SignatureDoesNotMatch"
            | "IncompleteSignature"
            | "ExpiredTokenException"
            | "AccessDeniedException"
            | "NotAuthorized"
            | "InvalidClientTokenId"
    );
    if refused_key || matches!(status, 401 | 403) {
        return ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{text}. Check the access key of the DSN, or set one in Data source settings (source.credentials \
                 {{kind: amazonathena, dsn, access_key_id, secret_access_key, session_token?}})"
            ),
        );
    }
    match e.kind.as_str() {
        "InvalidRequestException" | "MetadataException" | "ResourceNotFoundException" => {
            ConnectError::new(ConnectErrorKind::DataSource, text)
        }
        _ => net(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints() {
        let e = Endpoint::parse("HTTPS://Athena.EU-West-1.amazonaws.com/").unwrap();
        assert_eq!(e, Endpoint::regional("eu-west-1"));
        let e = Endpoint::parse("http://127.0.0.1:9000").unwrap();
        assert_eq!((e.tls, e.authority().as_str()), (false, "127.0.0.1:9000"));
        for bad in [
            "athena.us-east-1.amazonaws.com",
            "https://",
            "https://h/x",
            "https://u@h",
            "ftp://h",
        ] {
            assert!(Endpoint::parse(bad).is_err(), "{bad}");
        }
    }
}
