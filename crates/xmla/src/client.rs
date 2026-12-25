//! One XML for Analysis endpoint over HTTP(S) (Microsoft Learn, *Configure HTTP access to
//! Analysis Services on IIS*: the URL of `msmdpump.dll`): each request is a `POST` of a SOAP
//! envelope ([`crate::soap`]) with the headers [MS-SSAS] 2.1.2 requires (`Content-Type:
//! text/xml`, the `SOAPAction` of its method, `X-Transport-Caps-Negotiation-Flags: 0,0,0,0,0`:
//! clear text XML both ways, no compression, [MS-SSAS] 3.2.3), the credential in `Authorization`
//! (Basic, or a Microsoft Entra token as a bearer token). The answer is read whole, at most the
//! byte cap, then parsed ([`crate::answer`]); a SOAP fault comes with HTTP 500 (SOAP 1.1 over
//! HTTP) and is read as the error it carries.
//!
//! Every exchange is bounded: one deadline from the connection to the last byte (the command
//! timeout) and the answer's bytes. No proxy, no redirect: requests go to the endpoint the query
//! names and nowhere else. The credential goes only in the request's header and appears in no
//! message, log or error.
//!
//! Role: connect connector

use std::io::Read;
use std::time::Duration;

use base64::Engine;
use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteRows};

use crate::answer::{self, PRODUCT};
use crate::{Credential, Endpoint, Settings};

/// An endpoint and how it is reached.
#[derive(Debug)]
pub(crate) struct Client {
    agent: ureq::Agent,
    url: String,
    max_bytes: u64,
    timeout: Duration,
}

fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

impl Client {
    /// A client of `endpoint` (over plain HTTP when `settings.encrypt` is off), each request
    /// within `settings.command_timeout`.
    pub(crate) fn new(endpoint: &Endpoint, settings: &Settings) -> Self {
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
        let tls = endpoint.tls && settings.encrypt;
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
        Self {
            agent,
            url: endpoint.url(tls),
            max_bytes: settings.max_response_bytes,
            timeout: settings.command_timeout,
        }
    }

    /// Sends the envelope `body` of the method `action` (`Discover`, `Execute`) and reads its
    /// rowset, at most `max_rows` rows.
    pub(crate) fn call(
        &self,
        credential: &Credential,
        action: &str,
        body: String,
        max_rows: usize,
    ) -> Result<RemoteRows, ConnectError> {
        self.call_with(credential, action, body, |bytes| {
            answer::read_answer(bytes, max_rows)
        })
    }

    /// Sends the envelope `body` of the method `action` and reads its answer with `read`, which
    /// gives a SOAP fault or an exception as a `DataSource` error.
    pub(crate) fn call_with<T>(
        &self,
        credential: &Credential,
        action: &str,
        body: String,
        read: impl Fn(&[u8]) -> Result<T, ConnectError>,
    ) -> Result<T, ConnectError> {
        let mut req = self
            .agent
            .post(&self.url)
            .header("Content-Type", "text/xml")
            .header("Accept", "text/xml")
            .header("SOAPAction", &format!("\"{}:{action}\"", crate::soap::NS_XMLA))
            // NEGO, REQ_SX, REQ_XPRESS, RESP_SX, RESP_XPRESS: every request is a first one, in
            // and out as clear text XML
            .header("X-Transport-Caps-Negotiation-Flags", "0,0,0,0,0");
        match credential {
            Credential::Anonymous => {}
            Credential::Basic { user, password } => {
                let pair = format!("{user}:{}", password.text());
                let encoded = base64::engine::general_purpose::STANDARD.encode(pair.as_bytes());
                req = req.header("Authorization", &format!("Basic {encoded}"));
            }
            Credential::Token(t) => {
                req = req.header("Authorization", &format!("Bearer {}", t.text()));
            }
        }
        let resp = req.send(body).map_err(|e| {
            if matches!(e, ureq::Error::Timeout(_)) {
                net(format!(
                    "{PRODUCT}: the request did not finish within its command timeout ({} s)",
                    self.timeout.as_secs()
                ))
            } else {
                net(format!(
                    "{PRODUCT}: the request to {} failed: {}",
                    self.url,
                    e.to_string().chars().take(300).collect::<String>()
                ))
            }
        })?;
        let status = resp.status().as_u16();
        if matches!(status, 401 | 403) {
            return Err(ConnectError::new(
                ConnectErrorKind::Credentials,
                format!(
                    "{PRODUCT}: {} refused the credentials (HTTP {status}): sign in again or enter other credentials",
                    self.url
                ),
            ));
        }
        let limit = if (200..300).contains(&status) || status == 500 {
            self.max_bytes
        } else {
            64 << 10
        };
        let mut bytes = Vec::new();
        let mut r = resp.into_body().into_with_config().limit(limit).reader();
        r.read_to_end(&mut bytes).map_err(|e| {
            let text = e.to_string();
            if text.to_ascii_lowercase().contains("limit") {
                ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!(
                        "{PRODUCT}: the answer is larger than {} MiB",
                        self.max_bytes >> 20
                    ),
                )
            } else if matches!(e.kind(), std::io::ErrorKind::TimedOut) || text.contains("imeout") {
                net(format!(
                    "{PRODUCT}: the request did not finish within its command timeout ({} s)",
                    self.timeout.as_secs()
                ))
            } else {
                net(format!(
                    "{PRODUCT}: reading the answer failed: {}",
                    text.chars().take(300).collect::<String>()
                ))
            }
        })?;
        match status {
            200..=299 => read(&bytes),
            // a SOAP fault comes with 500; another body is the server's own error page
            500 => match read(&bytes) {
                Err(e) if e.kind == ConnectErrorKind::DataSource => Err(e),
                _ => Err(net(format!("{PRODUCT}: {} answered HTTP 500", self.url))),
            },
            _ => Err(net(format!("{PRODUCT}: {} answered HTTP {status}", self.url))),
        }
    }
}
