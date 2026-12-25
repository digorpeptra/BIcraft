//! One cluster's SQL endpoint over HTTP(S), in either dialect ([`Dialect`]): OpenSearch's SQL
//! plugin (OpenSearch documentation, *SQL and PPL API*: `POST /_plugins/_sql?format=jdbc`, closed
//! with `POST /_plugins/_sql/close`) or Elasticsearch's SQL API (Elastic documentation, *SQL REST
//! API* and *Paginating through a large response*: `POST /_sql?format=json`, closed with `POST
//! /_sql/close`). A statement's JSON body carries the `query` and, to page, a `fetch_size`; each
//! later page is the same `POST` with the previous page's `cursor` alone, until a page has none.
//! A read stopped early (a row cap, a row limit, an error) closes its cursor.
//!
//! Requests sign in as the source's credential says ([`Credential`]): none, basic
//! authentication, or AWS Signature Version 4 for service `es` ([`bicraft_sigv4`]: `host`,
//! `x-amz-content-sha256` with the body's SHA-256, `x-amz-date` and, for temporary credentials,
//! `x-amz-security-token`, all signed) in the credential's region or the one the
//! `*.<region>.es.amazonaws.com` host names. A credential goes only over HTTPS unless the
//! settings allow plain HTTP for tests, and the password, secret access key and session token
//! appear in no message, log or error.
//!
//! Every exchange is bounded: one deadline for the whole statement, each page's bytes, the
//! number of pages. No proxy and no redirect: requests go to the server the call names, under its
//! path prefix when the URL has one (an Elasticsearch cluster behind a proxy, [`Client::with_prefix`]).
//!
//! Role: connect connector

use std::time::{Duration, Instant};

use base64::Engine;
use bicraft_data::connect::{ConnectError, ConnectErrorKind};
use bicraft_sigv4::{Request, Scope};

use crate::answer::{self, Page};
use crate::{Credential, Dialect, Settings};

impl Dialect {
    /// The statement endpoint and its query parameters.
    fn sql_path(self) -> (&'static str, &'static [(&'static str, &'static str)]) {
        match self {
            Dialect::OpenSearch => ("/_plugins/_sql", &[("format", "jdbc")]),
            Dialect::Elasticsearch => ("/_sql", &[("format", "json")]),
        }
    }

    /// The endpoint that closes a cursor.
    fn close_path(self) -> &'static str {
        match self {
            Dialect::OpenSearch => "/_plugins/_sql/close",
            Dialect::Elasticsearch => "/_sql/close",
        }
    }
}
/// Most bytes of an error body read.
pub(crate) const ERROR_BYTES: u64 = 64 << 10;
/// Most rows of one page.
pub(crate) const MAX_PAGE_ROWS: usize = 1_000_000;
/// Longest wait for a cursor to close.
pub(crate) const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
/// The AWS service name of OpenSearch Service domains.
pub const SERVICE: &str = "es";

pub(crate) fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

/// What the page handler asks for next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flow {
    More,
    /// Enough rows: the cursor is closed.
    Stop,
}

/// The region an Amazon OpenSearch Service host names (`search-<domain>-<id>.<region>.es.amazonaws.com`,
/// `vpc-…` too).
pub fn region_of(host: &str) -> Option<String> {
    let rest = host.to_ascii_lowercase();
    let rest = rest.strip_suffix(".es.amazonaws.com")?;
    let region = rest.rsplit('.').next()?;
    let ok = !region.is_empty()
        && region.len() <= 64
        && region
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-');
    ok.then(|| region.to_string())
}

/// One request's method (`POST` or `DELETE`), path (under the client's prefix) and query
/// parameters.
pub(crate) struct Target<'a> {
    pub(crate) method: &'static str,
    pub(crate) path: &'a str,
    pub(crate) query: &'a [(&'a str, &'a str)],
}

impl<'a> Target<'a> {
    pub(crate) fn post(path: &'a str, query: &'a [(&'a str, &'a str)]) -> Self {
        Self {
            method: "POST",
            path,
            query,
        }
    }
}

/// A cluster's address and how it is reached.
#[derive(Debug)]
pub(crate) struct Client {
    dialect: Dialect,
    agent: ureq::Agent,
    tls: bool,
    /// Lower case, an IPv6 address without brackets.
    host: String,
    port: u16,
    /// The path every request goes under: empty, or `/segment[/segment…]` without a trailing `/`.
    prefix: String,
    pub(crate) timeout: Duration,
    pub(crate) max_page_bytes: u64,
    pub(crate) max_pages: usize,
    credentials_over_http: bool,
}

impl Client {
    pub(crate) fn new(dialect: Dialect, host: &str, port: u16, tls: bool, settings: &Settings) -> Self {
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
                .https_only(tls)
                .max_redirects(0)
                .proxy(None)
                .timeout_connect(Some(settings.connect_timeout))
                .timeout_global(Some(settings.request_timeout))
                .tls_config(tls_config.build())
                .user_agent(concat!("bicraft/", env!("CARGO_PKG_VERSION")))
                .build(),
        );
        Self {
            dialect,
            agent,
            tls,
            host: host.to_ascii_lowercase(),
            port,
            prefix: String::new(),
            timeout: settings.request_timeout,
            max_page_bytes: settings.max_page_bytes,
            max_pages: settings.max_pages,
            credentials_over_http: settings.credentials_over_http,
        }
    }

    /// Sends every request under `prefix` (checked by the caller: empty, or `/segment…` without
    /// a trailing `/`, no `.` or `..` segment).
    pub(crate) fn with_prefix(mut self, prefix: &str) -> Self {
        self.prefix = prefix.to_string();
        self
    }

    /// `host[:port]`, the port when it is not the scheme's (the `Host` header's value).
    fn authority(&self) -> String {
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

    pub(crate) fn origin(&self) -> String {
        format!(
            "{}://{}",
            if self.tls { "https" } else { "http" },
            self.authority()
        )
    }

    fn timed_out(&self) -> ConnectError {
        net(format!(
            "{}: the query did not finish within {} s",
            self.dialect.product(),
            self.timeout.as_secs()
        ))
    }

    /// Runs `sql`, paging by `fetch_size` rows when given, handing each page to `page` (the
    /// first one carries the schema) until the last page, or until `page` stops the read.
    pub(crate) fn run(
        &self,
        credential: &Credential,
        sql: &str,
        fetch_size: Option<u32>,
        page: &mut dyn FnMut(Page) -> Result<Flow, ConnectError>,
    ) -> Result<(), ConnectError> {
        let deadline = Instant::now()
            .checked_add(self.timeout)
            .unwrap_or_else(Instant::now);
        let mut body = serde_json::json!({ "query": sql });
        if let (Some(n), Some(o)) = (fetch_size, body.as_object_mut()) {
            o.insert("fetch_size".into(), n.into());
        }
        let mut body = body.to_string();
        let mut pages = 0usize;
        loop {
            pages = pages.saturating_add(1);
            if pages > self.max_pages {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!(
                        "{}: the answer has more than {} pages",
                        self.dialect.product(),
                        self.max_pages
                    ),
                ));
            }
            let (path, query) = self.dialect.sql_path();
            let target = Target::post(path, query);
            let bytes = self.send(credential, &target, &body, deadline, self.max_page_bytes)?;
            let p = answer::read_page_of(self.dialect, &bytes, MAX_PAGE_ROWS)?;
            let cursor = p.cursor.clone();
            let flow = page(p);
            match (flow, cursor) {
                (Ok(Flow::More), Some(c)) => body = serde_json::json!({ "cursor": c }).to_string(),
                (Ok(_), None) => return Ok(()),
                (Ok(Flow::Stop), Some(c)) => {
                    self.close(credential, &c);
                    return Ok(());
                }
                (Err(e), cursor) => {
                    if let Some(c) = cursor {
                        self.close(credential, &c);
                    }
                    return Err(e);
                }
            }
        }
    }

    /// Closes `cursor`, waiting at most [`CLOSE_TIMEOUT`]; the answer is not read.
    fn close(&self, credential: &Credential, cursor: &str) {
        let deadline = Instant::now()
            .checked_add(CLOSE_TIMEOUT)
            .unwrap_or_else(Instant::now);
        let body = serde_json::json!({ "cursor": cursor }).to_string();
        let _ = self.send(
            credential,
            &Target::post(self.dialect.close_path(), &[]),
            &body,
            deadline,
            ERROR_BYTES,
        );
    }

    /// The `Authorization` header (and SigV4's other headers) of one request.
    fn headers(
        &self,
        credential: &Credential,
        method: &str,
        path: &str,
        query: &[(&str, &str)],
        body: &str,
    ) -> Result<Vec<(&'static str, String)>, ConnectError> {
        if !matches!(credential, Credential::Anonymous) && !self.tls && !self.credentials_over_http {
            return Err(ConnectError::new(
                ConnectErrorKind::Credentials,
                format!(
                    "{}: a password or an access key is used only over HTTPS, and this connection is plain \
                     HTTP ({}); connect over HTTPS, or without signing in",
                    self.dialect.product(),
                    match self.dialect {
                        Dialect::OpenSearch => "UseSSL false",
                        Dialect::Elasticsearch => "an http:// URL",
                    }
                ),
            ));
        }
        Ok(match credential {
            Credential::Anonymous => Vec::new(),
            Credential::Basic { user, password } => vec![(
                "Authorization",
                format!(
                    "Basic {}",
                    base64::engine::general_purpose::STANDARD.encode(format!("{user}:{}", password.text()))
                ),
            )],
            Credential::Aws { key, region } => {
                let region = match region.clone().or_else(|| region_of(&self.host)) {
                    Some(r) => r,
                    None => {
                        return Err(ConnectError::new(
                            ConnectErrorKind::Credentials,
                            format!(
                                "{}: AWS Signature Version 4 needs the region, and {} names none: enter it with \
                                 the access key (source.credentials {{kind: opensearch, authentication: aws_sigv4, \
                                 region, …}})",
                                self.dialect.product(),
                                self.host
                            ),
                        ));
                    }
                };
                let date = jiff::Timestamp::now().strftime("%Y%m%dT%H%M%SZ").to_string();
                let payload = bicraft_sigv4::sha256_hex(body.as_bytes());
                let host = self.authority();
                let mut signed: Vec<(&str, &str)> = vec![
                    ("host", &host),
                    ("x-amz-content-sha256", &payload),
                    ("x-amz-date", &date),
                ];
                if let Some(t) = key.session_token() {
                    signed.push(("x-amz-security-token", t));
                }
                let scope = Scope {
                    date_time: &date,
                    region: &region,
                    service: SERVICE,
                };
                let s = bicraft_sigv4::sign(
                    key,
                    &scope,
                    &Request {
                        method,
                        path,
                        query,
                        headers: &signed,
                        payload_hash: &payload,
                    },
                )
                .map_err(|m| {
                    ConnectError::new(
                        ConnectErrorKind::Credentials,
                        format!("{}: {m}", self.dialect.product()),
                    )
                })?;
                let mut out = vec![
                    ("x-amz-content-sha256", payload.clone()),
                    ("x-amz-date", date.clone()),
                    ("Authorization", s.authorization),
                ];
                if let Some(t) = key.session_token() {
                    out.push(("x-amz-security-token", t.to_string()));
                }
                out
            }
        })
    }

    /// One request of `body` (JSON) to `target` under the prefix, reading at most `max_bytes` of
    /// a successful answer.
    pub(crate) fn send(
        &self,
        credential: &Credential,
        target: &Target<'_>,
        body: &str,
        deadline: Instant,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ConnectError> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(self.timed_out());
        }
        let (method, query) = (target.method, target.query);
        let path = format!("{}{}", self.prefix, target.path);
        let mut url = format!("{}{path}", self.origin());
        let q = bicraft_sigv4::canonical_query(query);
        if !q.is_empty() {
            url.push('?');
            url.push_str(&q);
        }
        let headers = self.headers(credential, method, &path, query, body)?;
        let req = match method {
            "DELETE" => self.agent.delete(&url).force_send_body(),
            _ => self.agent.post(&url),
        };
        let mut req = req
            .config()
            .timeout_global(Some(remaining))
            .build()
            .header("Content-Type", "application/json");
        for (n, v) in &headers {
            req = req.header(*n, v.as_str());
        }
        let resp = req
            .send(body)
            .map_err(|e| credential.scrub_error(self.failed(&e)))?;
        let status = resp.status().as_u16();
        let body = resp.into_body();
        if status == 200 {
            return body
                .into_with_config()
                .limit(max_bytes)
                .read_to_vec()
                .map_err(|e| credential.scrub_error(self.failed(&e)));
        }
        let text = body
            .into_with_config()
            .limit(ERROR_BYTES)
            .read_to_vec()
            .unwrap_or_default();
        Err(credential.scrub_error(failed(self.dialect, status, &text, credential)))
    }

    /// A request or body error: the deadline, the byte cap or the connection.
    fn failed(&self, e: &ureq::Error) -> ConnectError {
        let text = e.to_string();
        let lower = text.to_ascii_lowercase();
        match e {
            ureq::Error::Timeout(_) => self.timed_out(),
            ureq::Error::BodyExceedsLimit(_) => ConnectError::new(
                ConnectErrorKind::Limit,
                format!(
                    "{}: a page of the answer is larger than {} bytes",
                    self.dialect.product(),
                    self.max_page_bytes
                ),
            ),
            _ if lower.contains("timeout") || lower.contains("timed out") => self.timed_out(),
            _ => net(format!(
                "{}: the request to {} failed: {}",
                self.dialect.product(),
                self.origin(),
                text.chars().take(300).collect::<String>()
            )),
        }
    }
}

/// The error of an HTTP error status: a refused sign-in, a refused statement (a catchable
/// `DataSource.Error`), or another failure of the service.
fn failed(d: Dialect, status: u16, body: &[u8], credential: &Credential) -> ConnectError {
    let detail = match answer::read_error(body) {
        Some(e) if !e.text().is_empty() => format!(": {}", e.text()),
        _ => {
            let t: String = String::from_utf8_lossy(body).trim().chars().take(300).collect();
            if t.is_empty() {
                String::new()
            } else {
                format!(": {t}")
            }
        }
    };
    let text = format!("{} answered HTTP {status}{detail}", d.product());
    match status {
        401 | 403 => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{text}. The cluster refused the {} sign-in: set the credentials in Data source settings \
                 (source.credentials {{{}, …}})",
                credential.kind(),
                match d {
                    Dialect::OpenSearch =>
                        "kind: opensearch, server, authentication: anonymous | basic | aws_sigv4",
                    Dialect::Elasticsearch =>
                        "kind: elasticsearch, server, authentication: anonymous | basic",
                }
            ),
        ),
        400 | 404 => ConnectError::new(ConnectErrorKind::DataSource, text),
        _ => net(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_of_hosts() {
        assert_eq!(
            region_of("search-sales-abc123.EU-West-3.es.amazonaws.com").as_deref(),
            Some("eu-west-3")
        );
        assert_eq!(
            region_of("vpc-logs-x.us-east-1.es.amazonaws.com").as_deref(),
            Some("us-east-1")
        );
        assert_eq!(region_of("opensearch.example.com"), None);
        assert_eq!(region_of(".es.amazonaws.com"), None);
    }
}
