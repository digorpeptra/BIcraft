//! One ClickHouse server over its HTTP interface (ClickHouse documentation, *HTTP Interface*):
//! each statement is a `POST /` whose body is the SQL, with the database, the output format
//! (`default_format=JSONCompactEachRowWithNamesAndTypes`) and the settings of [`sql::SETTINGS`]
//! as URL parameters, signed in with the `X-ClickHouse-User` and `X-ClickHouse-Key` headers.
//! The answer is read line by line as it arrives ([`reply`]), so a large one is never held
//! whole.
//!
//! Every exchange is bounded: one deadline from the connection to the last byte of the body
//! (the command timeout), the body's bytes, each line's bytes and the rows. No proxy, no
//! redirect: requests go to the server the query names and nowhere else. The password goes
//! only in the request's header and appears in no message, log or error.
//!
//! Role: connect connector

use std::io::BufReader;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn};

use crate::{Credential, Settings, reply, sql};

/// The format every statement answers in.
pub const FORMAT: &str = "JSONCompactEachRowWithNamesAndTypes";

/// A server's address and how it is reached.
#[derive(Debug, Clone)]
pub(crate) struct Client {
    agent: ureq::Agent,
    base: String,
    database: Option<String>,
    max_bytes: u64,
    timeout: Duration,
}

fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

/// `text` as a URL query component.
fn encode(text: &str) -> String {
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

impl Client {
    /// A client of `host:port` (`https` when `tls`), its statements run in `database` (the
    /// user's default one when `None`), each within `settings.command_timeout`.
    pub(crate) fn new(
        host: &str,
        port: u16,
        tls: bool,
        database: Option<String>,
        settings: &Settings,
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
            base: format!("{}://{host}:{port}/", if tls { "https" } else { "http" }),
            database,
            max_bytes: settings.max_response_bytes,
            timeout: settings.command_timeout,
        })
    }

    /// The URL of a statement: the format, the database and the settings.
    fn url(&self) -> String {
        let mut url = format!("{}?default_format={FORMAT}", self.base);
        if let Some(db) = self.database.as_deref() {
            url.push_str("&database=");
            url.push_str(&encode(db));
        }
        for (k, v) in sql::SETTINGS {
            url.push_str(&format!("&{k}={v}"));
        }
        url
    }

    /// Runs `statement`, handing each row to `row` as it arrives: the answer's columns. More
    /// than `max_rows` rows is [`ConnectErrorKind::Limit`].
    pub(crate) fn run(
        &self,
        credential: &Credential,
        statement: &str,
        max_rows: usize,
        row: &mut reply::RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        let url = self.url();
        let sent = self
            .agent
            .post(&url)
            .header("X-ClickHouse-User", &credential.user)
            .header("X-ClickHouse-Key", credential.password.text())
            .header("Content-Type", "text/plain; charset=utf-8")
            .send(statement);
        let resp = sent.map_err(|e| {
            let text = e.to_string();
            if matches!(e, ureq::Error::Timeout(_)) {
                net(format!(
                    "ClickHouse: the query did not finish within its CommandTimeout ({} s)",
                    self.timeout.as_secs()
                ))
            } else {
                net(format!(
                    "ClickHouse: the request to {} failed: {}",
                    self.base,
                    text.chars().take(300).collect::<String>()
                ))
            }
        })?;
        let status = resp.status().as_u16();
        let reader = resp.into_body().into_with_config().limit(self.max_bytes).reader();
        let mut r = BufReader::new(reader);
        if !(200..300).contains(&status) {
            // an error's text: the first 64 KiB at most
            let mut text = Vec::new();
            let _ = std::io::Read::read_to_end(&mut std::io::Read::take(&mut r, 64 << 10), &mut text);
            return Err(reply::server_error(&String::from_utf8_lossy(&text), Some(status)));
        }
        reply::read(&mut r, max_rows, row)
    }
}
