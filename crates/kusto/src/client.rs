//! One Kusto cluster over its REST API (Microsoft Learn, *Query/management HTTP request*): a
//! query is a `POST /v2/rest/query`, a management command a `POST /v1/rest/mgmt`, each a JSON
//! body `{"db", "csl", "properties": {"Options": {…}}}` with the access token in
//! `Authorization: Bearer …`. A query's answer is read as it arrives ([`reply::read`]), so a
//! large one is never held whole; a command's answer is small and read whole (at most
//! [`MGMT_BYTES`]).
//!
//! Every exchange is bounded: one deadline from the connection to the last byte of the body
//! (the command timeout), the body's bytes and the rows. No proxy, no redirect: requests go to
//! the cluster the query names and nowhere else. The token goes only in the request's header and
//! appears in no message, log or error.
//!
//! A query nobody waits for any more is stopped by `.cancel query` and its client request id (Microsoft Learn, *.cancel query
//! command*), which is its own.
//!
//! Role: connect connector

use std::io::{BufReader, Read};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteRows};
use bicraft_env::deadline;
use serde_json::{Map, Value, json};

use crate::{Settings, Token, reply};

/// Largest answer of a management command (bytes).
pub const MGMT_BYTES: u64 = 16 << 20;

/// A cluster's address and how it is reached.
#[derive(Debug)]
pub(crate) struct Client {
    agent: ureq::Agent,
    base: String,
    max_bytes: u64,
    timeout: Duration,
    /// The `ClientRequestIdPrefix` option.
    request_prefix: String,
    /// What tells this client's requests from any other's.
    own: String,
    sent: AtomicU64,
}

fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

impl Client {
    /// A client of `host:port` (`https` when `tls`), each request within
    /// `settings.command_timeout`.
    pub(crate) fn new(
        host: &str,
        port: u16,
        tls: bool,
        settings: &Settings,
        request_prefix: String,
    ) -> Result<Self, ConnectError> {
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
                .timeout_global(Some(settings.command_timeout))
                .tls_config(tls_config.build())
                .user_agent(concat!("bicraft/", env!("CARGO_PKG_VERSION")))
                .build(),
        );
        let host = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.to_string()
        };
        Ok(Self {
            agent,
            base: format!("{}://{host}:{port}", if tls { "https" } else { "http" }),
            max_bytes: settings.max_response_bytes,
            timeout: settings.command_timeout,
            request_prefix,
            own: bicraft_data::wire::statement_id().replacen('-', ";", 1),
            sent: AtomicU64::new(0),
        })
    }

    /// The client request id of the next request.
    fn request_id(&self) -> String {
        let n = self.sent.fetch_add(1, Ordering::Relaxed);
        format!("{}{};{n}", self.request_prefix, self.own)
    }

    /// Sends `csl` to `path` as the request `id`: the status and the body.
    fn post(
        &self,
        (path, id): (&str, &str),
        token: &Token,
        db: Option<&str>,
        csl: &str,
        options: &Map<String, Value>,
    ) -> Result<(u16, ureq::Body), ConnectError> {
        let mut body = json!({"csl": csl, "properties": {"Options": options}});
        if let (Some(db), Some(o)) = (db, body.as_object_mut()) {
            o.insert("db".into(), json!(db));
        }
        let url = format!("{}{path}", self.base);
        let sent = self
            .agent
            .post(&url)
            .header("Authorization", &format!("Bearer {}", token.text()))
            .header("Accept", "application/json")
            .header("Content-Type", "application/json; charset=utf-8")
            .header("x-ms-app", "bicraft")
            .header(
                "x-ms-client-version",
                concat!("bicraft/", env!("CARGO_PKG_VERSION")),
            )
            .header("x-ms-client-request-id", id)
            .send(body.to_string());
        let resp = sent.map_err(|e| {
            if matches!(e, ureq::Error::Timeout(_)) {
                net(format!(
                    "{}: the query did not finish within its command timeout ({} s)",
                    reply::PRODUCT,
                    self.timeout.as_secs()
                ))
            } else {
                net(format!(
                    "{}: the request to {} failed: {}",
                    reply::PRODUCT,
                    self.base,
                    e.to_string().chars().take(300).collect::<String>()
                ))
            }
        })?;
        Ok((resp.status().as_u16(), resp.into_body()))
    }

    /// The error of an HTTP error status: its body's first 64 KiB.
    fn failed(body: ureq::Body, status: u16) -> ConnectError {
        let mut text = Vec::new();
        let mut r = body.into_with_config().limit(64 << 10).reader();
        let _ = r.read_to_end(&mut text);
        reply::server_error(&String::from_utf8_lossy(&text), status)
    }

    /// Runs the query `csl` in `db` with the request `options`, handing each row of its primary
    /// result to `row` as it arrives: the result's columns. More than `max_rows` rows is
    /// [`ConnectErrorKind::Limit`].
    pub(crate) fn query(
        &self,
        token: &Token,
        db: &str,
        csl: &str,
        options: &Map<String, Value>,
        max_rows: usize,
        row: &mut reply::RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        let id = self.request_id();
        let begun = Instant::now();
        let read = self.answer(token, (db, csl, &id), options, max_rows, row);
        if read.is_err() && (deadline::passed() || begun.elapsed() >= self.timeout) {
            deadline::tell(|| {
                let quoted = id.replace('\\', "\\\\").replace('"', "\\\"");
                let _ = self.mgmt(token, Some(db), &format!(".cancel query \"{quoted}\""), 1);
            });
        }
        read
    }

    /// The answer to the query `csl`, the request `id`, as [`Client::query`] hands it over.
    fn answer(
        &self,
        token: &Token,
        (db, csl, id): (&str, &str, &str),
        options: &Map<String, Value>,
        max_rows: usize,
        row: &mut reply::RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        let (status, body) = self.post(("/v2/rest/query", id), token, Some(db), csl, options)?;
        if !(200..300).contains(&status) {
            return Err(Self::failed(body, status));
        }
        let reader = body.into_with_config().limit(self.max_bytes).reader();
        let mut r = BufReader::new(reader);
        reply::read(&mut r, max_rows, row)
    }

    /// Runs the management command `csl` (in `db` when given): its first table, at most
    /// `max_rows` rows.
    pub(crate) fn mgmt(
        &self,
        token: &Token,
        db: Option<&str>,
        csl: &str,
        max_rows: usize,
    ) -> Result<RemoteRows, ConnectError> {
        let (status, body) = self.post(("/v1/rest/mgmt", &self.request_id()), token, db, csl, &Map::new())?;
        if !(200..300).contains(&status) {
            return Err(Self::failed(body, status));
        }
        let mut bytes = Vec::new();
        let mut r = body.into_with_config().limit(MGMT_BYTES).reader();
        r.read_to_end(&mut bytes).map_err(|e| {
            let text = e.to_string();
            if text.to_ascii_lowercase().contains("limit") {
                ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!(
                        "{}: the answer of `{csl}` is larger than {} MiB",
                        reply::PRODUCT,
                        MGMT_BYTES >> 20
                    ),
                )
            } else {
                net(format!("{}: reading the answer failed: {text}", reply::PRODUCT))
            }
        })?;
        reply::read_v1(&bytes, max_rows)
    }
}
