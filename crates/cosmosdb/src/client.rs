//! One Azure Cosmos DB account endpoint over its REST API: GET listings and POST queries with
//! `x-ms-date`, `x-ms-version` ([`crate::API_VERSION`]) and the master-key authorization token
//! ([`crate::sign`]), `x-ms-continuation` sent and read back for paging.
//!
//! Every exchange is bounded: one deadline from the connection to the last byte of the body
//! (the request timeout) and the body's bytes. No proxy, no redirect: requests go to the
//! endpoint the query names and nowhere else. A throttled answer (HTTP 429, the account's request
//! units used up; for the v2 connector also 408 and 412, as Learn's `NUMBER_OF_RETRIES` says) is
//! retried after the wait the service names in `x-ms-retry-after-ms`, else after a backoff, within
//! [`Settings::retry`]'s bounds ([`bicraft_data::retry`]); past them it is the error, naming the
//! wait. The key appears in no message, log or error.
//!
//! Role: connect connector

use std::io::Read;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};
use bicraft_data::retry::{Retry, Throttle};

use crate::{AccountKey, Endpoint, Settings, answer, sign};

/// The product name errors start with.
pub(crate) const PRODUCT: &str = "Azure Cosmos DB";
/// Most bytes of an error body read.
const ERROR_BYTES: u64 = 64 << 10;

pub(crate) fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

pub(crate) fn limit(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Limit, message.into())
}

/// A successful answer: its `x-ms-continuation` header and its body.
pub(crate) struct Answer {
    pub continuation: Option<String>,
    pub body: Vec<u8>,
}

/// What one request gave.
enum Once {
    Done(Answer),
    /// A status retried (HTTP 429, and the client's others): the status, the wait the service
    /// named (`x-ms-retry-after-ms`) and the error body.
    Throttled {
        status: u16,
        wait: Option<Duration>,
        body: Vec<u8>,
    },
}

/// One request: the path's segments (`dbs`, `<db>`, `colls`, …), the resource type and link the
/// token signs, and a query's body (a POST) or none (a GET).
pub(crate) struct Request<'a> {
    pub segments: &'a [&'a str],
    pub resource_type: &'a str,
    pub resource_link: &'a str,
    pub query: Option<&'a [u8]>,
    pub continuation: Option<&'a str>,
}

/// An account's endpoint and how it is reached.
#[derive(Debug)]
pub(crate) struct Client {
    agent: ureq::Agent,
    base: String,
    timeout: Duration,
    retry: Retry,
    /// The statuses sent again within `retry`'s bounds (429; the v2 connector's 408 and 412 too).
    retried: &'static [u16],
}

/// The statuses the v1 connector retries: 429 alone.
pub(crate) const RETRY_THROTTLED: &[u16] = &[429];
/// The statuses the v2 connector retries (Learn, *Azure Cosmos DB v2*, `NUMBER_OF_RETRIES`):
/// 408 Request Timeout, 412 Precondition Failed and 429 Too Many Requests.
pub(crate) const RETRY_V2: &[u16] = &[408, 412, 429];

impl Client {
    pub(crate) fn new(e: &Endpoint, settings: &Settings, retried: &'static [u16]) -> Self {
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
            base: e.base(),
            timeout: settings.request_timeout,
            retry: settings.retry,
            retried,
        }
    }

    /// Sends `r`, reading at most `max_bytes` of the answer's body; a throttled request is sent
    /// again within the settings' bounds.
    pub(crate) fn send(
        &self,
        key: &AccountKey,
        r: &Request<'_>,
        max_bytes: u64,
    ) -> Result<Answer, ConnectError> {
        let mut throttle = Throttle::new(self.retry);
        loop {
            match self.send_once(key, r, max_bytes)? {
                Once::Done(a) => return Ok(a),
                Once::Throttled { status, wait, body } => {
                    if !throttle.wait(wait) {
                        return Err(failed(status, &body, &shown(r.segments), &throttle.said()));
                    }
                }
            }
        }
    }

    /// Sends `r` once.
    fn send_once(&self, key: &AccountKey, r: &Request<'_>, max_bytes: u64) -> Result<Once, ConnectError> {
        let mut url = self.base.clone();
        for s in r.segments {
            url.push('/');
            url.push_str(&bicraft_env::encode::url_part(s));
        }
        let date = jiff::Timestamp::now()
            .strftime("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();
        let verb = if r.query.is_some() { "POST" } else { "GET" };
        let auth = sign::token(key.bytes(), verb, r.resource_type, r.resource_link, &date);
        let headers: Vec<(&str, &str)> = [
            ("x-ms-date", date.as_str()),
            ("x-ms-version", crate::API_VERSION),
            ("Authorization", auth.as_str()),
            ("Accept", "application/json"),
        ]
        .into_iter()
        .chain(r.continuation.map(|c| ("x-ms-continuation", c)))
        .collect();
        let sent = match r.query {
            Some(body) => {
                let mut req = self.agent.post(&url);
                for (n, v) in &headers {
                    req = req.header(*n, *v);
                }
                req.header("Content-Type", "application/query+json")
                    .header("x-ms-documentdb-isquery", "True")
                    .header("x-ms-documentdb-query-enablecrosspartition", "True")
                    .header("x-ms-max-item-count", "-1")
                    .send(body)
            }
            None => {
                let mut req = self.agent.get(&url);
                for (n, v) in &headers {
                    req = req.header(*n, *v);
                }
                req.call()
            }
        };
        let resp = sent.map_err(|e| {
            if matches!(e, ureq::Error::Timeout(_)) {
                net(format!(
                    "{PRODUCT}: the request did not finish within {} s",
                    self.timeout.as_secs()
                ))
            } else {
                net(format!(
                    "{PRODUCT}: the request to {} failed: {}",
                    self.base,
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
        let continuation = header("x-ms-continuation").filter(|c| !c.is_empty());
        let length = header("content-length").and_then(|l| l.trim().parse::<u64>().ok());
        let wait = header("x-ms-retry-after-ms")
            .and_then(|w| w.trim().parse::<u64>().ok())
            .map(Duration::from_millis);
        let body = resp.into_body();
        let shown = shown(r.segments);
        if !(200..300).contains(&status) {
            let mut text = Vec::new();
            let mut rd = body.into_with_config().limit(ERROR_BYTES).reader();
            let _ = rd.read_to_end(&mut text);
            if self.retried.contains(&status) {
                return Ok(Once::Throttled {
                    status,
                    wait,
                    body: text,
                });
            }
            return Err(failed(status, &text, &shown, ""));
        }
        if length.is_some_and(|l| l > max_bytes) {
            return Err(too_large(max_bytes, &shown));
        }
        let mut bytes = Vec::new();
        let rd = body.into_with_config().limit(u64::MAX).reader();
        rd.take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| net(format!("{PRODUCT}: reading the answer failed: {e}")))?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
            return Err(too_large(max_bytes, &shown));
        }
        Ok(Once::Done(Answer {
            continuation,
            body: bytes,
        }))
    }
}

fn shown(segments: &[&str]) -> String {
    format!("`{}`", segments.join("/").chars().take(200).collect::<String>())
}

fn too_large(max: u64, shown: &str) -> ConnectError {
    limit(format!(
        "{PRODUCT}: the answer for {shown} is larger than {max} bytes"
    ))
}

/// The error of an HTTP error status: a refused key, a missing database or collection, a
/// refused query (catchable `DataSource.Error`s), or another failure of the service; `retried`
/// says how a throttled request was retried ([`Throttle::said`]).
fn failed(status: u16, body: &[u8], shown: &str, retried: &str) -> ConnectError {
    let detail = match answer::read_error(body) {
        Some((c, m)) if !c.is_empty() && !m.is_empty() => format!(": {c}: {m}"),
        Some((c, m)) => format!(": {c}{m}"),
        None => String::new(),
    };
    let text = format!("{PRODUCT}: {shown} answered HTTP {status}{detail}");
    match status {
        401 | 403 => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{text}. Set the account key in Data source settings (source.credentials {{kind: cosmosdb, url, \
                 key}})"
            ),
        ),
        412 if !retried.is_empty() => {
            ConnectError::new(ConnectErrorKind::DataSource, format!("{text} ({retried})"))
        }
        400 | 404 | 409 | 412 => ConnectError::new(ConnectErrorKind::DataSource, text),
        429 => net(format!(
            "{text} (the account's request units are used up{}; try again later)",
            if retried.is_empty() {
                String::new()
            } else {
                format!(": {retried}")
            }
        )),
        408 if !retried.is_empty() => net(format!("{text} ({retried})")),
        _ => net(text),
    }
}
