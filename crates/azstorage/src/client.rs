//! One storage account endpoint over the Storage REST API: GET requests with `x-ms-date`,
//! `x-ms-version` ([`crate::API_VERSION`]) and the credential's authorization (a Shared Key
//! signature, [`crate::sign`]; `Authorization: Bearer` with a Microsoft Entra token; a shared
//! access signature appended to the query string, sent only over HTTPS or to a loopback address
//! (the storage emulator); none when anonymous). The Table service's requests ask for JSON with
//! minimal metadata, name [`crate::TABLE_API_VERSION`] and the OData version headers, and are
//! signed with the Table service's own string ([`sign::table_string_to_sign`]).
//!
//! Every exchange is bounded: one deadline from the connection to the last byte of the body
//! (the request timeout) and the body's bytes. No proxy, no redirect: requests go to the
//! account the query names and nowhere else. The key and the token appear in no message, log or
//! error.
//!
//! Role: connect connector

use std::io::Read;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};

use crate::{Credential, Endpoint, Settings, answer, sign};

/// The product name errors start with.
pub(crate) const PRODUCT: &str = "Azure Storage";
/// Most bytes of an error body read.
const ERROR_BYTES: u64 = 64 << 10;

pub(crate) fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

pub(crate) fn limit(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Limit, message.into())
}

/// A successful answer: its `x-ms-continuation` header (Data Lake listings), its
/// `x-ms-continuation-<name>` headers (Table listings: `nexttablename`, `nextpartitionkey`,
/// `nextrowkey`, names in lower case) and its body.
pub(crate) struct Answer {
    pub continuation: Option<String>,
    pub next: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Answer {
    /// The `x-ms-continuation-<name>` header's value, `name` in lower case.
    pub(crate) fn next(&self, name: &str) -> Option<&str> {
        self.next.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// An account's endpoint and how it is reached.
#[derive(Debug)]
pub(crate) struct Client {
    agent: ureq::Agent,
    base: String,
    /// The path prefix of every request (`/<account>` in path style, else empty).
    prefix: String,
    account: String,
    timeout: Duration,
    /// HTTPS, or a loopback address: where a shared access signature may be sent.
    sas_safe: bool,
    /// The Table service: its headers, JSON answers and Shared Key string.
    table: bool,
}

impl Client {
    pub(crate) fn new(e: &Endpoint, settings: &Settings, table: bool) -> Self {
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
        let host = if e.host.contains(':') {
            format!("[{}]", e.host)
        } else {
            e.host.clone()
        };
        Self {
            agent,
            base: match (e.tls, e.port) {
                (true, 443) => format!("https://{host}"),
                (false, 80) => format!("http://{host}"),
                (tls, port) => format!("{}://{host}:{port}", if tls { "https" } else { "http" }),
            },
            prefix: if e.path_style {
                format!("/{}", e.account)
            } else {
                String::new()
            },
            account: e.account.clone(),
            timeout: settings.request_timeout,
            sas_safe: e.tls || is_loopback(&e.host),
            table,
        }
    }

    /// GETs `segments` (container or filesystem, then the path; none: the service root) with
    /// the query parameters `query` (decoded), reading at most `max_bytes` of the body.
    pub(crate) fn get(
        &self,
        credential: &Credential,
        segments: &[&str],
        query: &[(&str, &str)],
        max_bytes: u64,
    ) -> Result<Answer, ConnectError> {
        let mut path = self.prefix.clone();
        for s in segments {
            path.push('/');
            path.push_str(&bicraft_env::encode::url_part(s));
        }
        self.request(credential, path, segments, query, max_bytes)
    }

    /// GETs a resource of the Table service: `resource` is sent as written (`Tables`,
    /// `mytable()`: the caller checks it holds only letters, digits and parentheses).
    pub(crate) fn get_table(
        &self,
        credential: &Credential,
        resource: &str,
        query: &[(&str, &str)],
        max_bytes: u64,
    ) -> Result<Answer, ConnectError> {
        let path = format!("{}/{resource}", self.prefix);
        self.request(credential, path, &[resource], query, max_bytes)
    }

    fn request(
        &self,
        credential: &Credential,
        mut path: String,
        segments: &[&str],
        query: &[(&str, &str)],
        max_bytes: u64,
    ) -> Result<Answer, ConnectError> {
        if path.is_empty() {
            path.push('/');
        }
        let mut url = format!("{}{path}", self.base);
        for (i, (n, v)) in query.iter().enumerate() {
            url.push(if i == 0 { '?' } else { '&' });
            url.push_str(&bicraft_env::encode::url_part(n));
            url.push('=');
            url.push_str(&bicraft_env::encode::url_part(v));
        }
        if let Credential::Sas(sas) = credential {
            if !self.sas_safe {
                return Err(ConnectError::new(
                    ConnectErrorKind::Credentials,
                    format!(
                        "{PRODUCT}: a shared access signature is sent over HTTPS only, and {} is not an HTTPS \
                         address",
                        self.base
                    ),
                ));
            }
            for (n, v) in sas.pairs() {
                if query.iter().any(|(q, _)| q.eq_ignore_ascii_case(n)) {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Credentials,
                        format!(
                            "{PRODUCT}: the shared access signature's parameter `{n}` is one the request sets"
                        ),
                    ));
                }
                url.push(if url.contains('?') { '&' } else { '?' });
                url.push_str(n);
                url.push('=');
                url.push_str(v);
            }
        }
        let date = jiff::Timestamp::now()
            .strftime("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();
        let version = if self.table {
            crate::TABLE_API_VERSION
        } else {
            crate::API_VERSION
        };
        let mut req = self
            .agent
            .get(&url)
            .header("x-ms-date", &date)
            .header("x-ms-version", version);
        if self.table {
            req = req
                .header("Accept", "application/json;odata=minimalmetadata")
                .header("DataServiceVersion", "3.0;NetFx")
                .header("MaxDataServiceVersion", "3.0;NetFx");
        }
        match credential {
            Credential::Key(k) => {
                let sts = if self.table {
                    let comp = query
                        .iter()
                        .find(|(n, _)| n.eq_ignore_ascii_case("comp"))
                        .map(|(_, v)| *v);
                    sign::table_string_to_sign("GET", &date, &self.account, &path, comp)
                } else {
                    sign::string_to_sign(
                        "GET",
                        &[("x-ms-date", &date), ("x-ms-version", version)],
                        &self.account,
                        &path,
                        query,
                    )
                };
                let auth = format!("SharedKey {}:{}", self.account, sign::signature(k.bytes(), &sts));
                req = req.header("Authorization", &auth);
            }
            Credential::Token(t) => {
                req = req.header("Authorization", &format!("Bearer {}", t.text()));
            }
            Credential::Sas(_) | Credential::Anonymous => {}
        }
        // no message shows a shared access signature or a token, even one a server echoes
        let scrub = |mut e: ConnectError| {
            match credential {
                Credential::Sas(sas) => e.message = sas.scrub(&e.message),
                Credential::Token(t) if t.text().len() >= 4 => {
                    e.message = e.message.replace(t.text(), "***");
                }
                _ => {}
            }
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
                        self.base,
                        e.to_string().chars().take(300).collect::<String>()
                    ))
                }
            })
            .map_err(scrub)?;
        let status = resp.status().as_u16();
        let header = |n: &str| {
            resp.headers()
                .get(n)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let continuation = header("x-ms-continuation").filter(|c| !c.is_empty());
        let next: Vec<(String, String)> = resp
            .headers()
            .iter()
            .filter_map(|(n, v)| {
                let n = n.as_str().to_ascii_lowercase();
                let name = n.strip_prefix("x-ms-continuation-")?.to_string();
                let v = v.to_str().ok()?.trim();
                (!v.is_empty()).then(|| (name, v.to_string()))
            })
            .take(8)
            .collect();
        let error_code = header("x-ms-error-code");
        let length = header("content-length").and_then(|l| l.trim().parse::<u64>().ok());
        let body = resp.into_body();
        if !(200..300).contains(&status) {
            let mut text = Vec::new();
            let mut r = body.into_with_config().limit(ERROR_BYTES).reader();
            let _ = r.read_to_end(&mut text);
            return Err(scrub(failed(status, error_code, &text, segments)));
        }
        if length.is_some_and(|l| l > max_bytes) {
            return Err(too_large(max_bytes, segments));
        }
        let mut bytes = Vec::new();
        let r = body.into_with_config().limit(u64::MAX).reader();
        r.take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| scrub(net(format!("{PRODUCT}: reading the answer failed: {e}"))))?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
            return Err(too_large(max_bytes, segments));
        }
        Ok(Answer {
            continuation,
            next,
            body: bytes,
        })
    }
}

/// Whether `host` is this machine (`localhost`, `127.0.0.0/8`, `::1`).
fn is_loopback(host: &str) -> bool {
    let h = host.trim_start_matches('[').trim_end_matches(']');
    h.eq_ignore_ascii_case("localhost") || h.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn shown(segments: &[&str]) -> String {
    if segments.is_empty() {
        "the account".to_string()
    } else {
        format!("`{}`", segments.join("/").chars().take(200).collect::<String>())
    }
}

fn too_large(max: u64, segments: &[&str]) -> ConnectError {
    limit(format!(
        "{PRODUCT}: the answer for {} is larger than {max} bytes",
        shown(segments)
    ))
}

/// The error of an HTTP error status: a refused credential, a missing item (a catchable
/// `DataSource.Error`), or another failure of the service.
fn failed(status: u16, header_code: Option<String>, body: &[u8], segments: &[&str]) -> ConnectError {
    let (code, message) = answer::read_error(body).unwrap_or_default();
    let code = if code.is_empty() {
        header_code.unwrap_or_default().chars().take(100).collect()
    } else {
        code
    };
    let detail = match (code.is_empty(), message.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!(": {code}"),
        (true, false) => format!(": {message}"),
        (false, false) => format!(": {code}: {message}"),
    };
    let text = format!("{PRODUCT}: {} answered HTTP {status}{detail}", shown(segments));
    match status {
        401 | 403 => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{text}. Set the account's credentials in Data source settings (source.credentials {{kind: \
                 azurestorage}}: the account key or an access token) or sign in with an organizational account"
            ),
        ),
        400 | 404 | 409 | 412 | 416 => ConnectError::new(ConnectErrorKind::DataSource, text),
        _ => net(text),
    }
}
