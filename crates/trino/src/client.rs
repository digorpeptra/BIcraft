//! One Trino coordinator (Starburst Enterprise is Trino) over Trino's client protocol (Trino
//! documentation, *Client protocol*): a statement is a `POST /v1/statement` whose body is the
//! SQL, sent with `X-Trino-User` and `X-Trino-Source` (and `X-Trino-Catalog` when the query names
//! one); its answer comes in pages, each fetched with a `GET` on the previous page's `nextUri`
//! until a page has none ([`reply`]). A query stopped early (a row or byte cap, the command
//! timeout, an error of the caller) is cancelled with a `DELETE` on its last `nextUri`. Answers
//! `429`, `502`, `503` and `504` are retried after a short wait, as the protocol asks.
//!
//! Every exchange is bounded: one deadline from the first request to the last byte of the last
//! page (the command timeout), each page's bytes ([`reply::MAX_PAGE`]), all pages' bytes and the
//! rows. No proxy, no redirect, and a `nextUri` on another scheme, host or port than the
//! server's is refused: requests go to the server the query names and nowhere else. The
//! password or access token goes only in the `Authorization` header (basic authentication, or a
//! bearer token, which names the user itself: no `X-Trino-User` then), only over HTTPS unless
//! [`Settings::password_over_http`] is set for tests, and appears in no message, log or error.
//! A role the coordinator set (`X-Trino-Set-Role`, the answer to `SET ROLE`) is read from the
//! answers and sent back as `X-Trino-Role` (Trino documentation, *Client protocol*).
//!
//! Role: connect connector

use std::time::{Duration, Instant};

use base64::Engine;
use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn};

use crate::{Credential, Settings, Token, reply};

/// How a statement signs in.
#[derive(Debug, Clone)]
pub(crate) enum Auth {
    /// A user name, with its password when it has one (basic authentication).
    Basic(Credential),
    /// An access token (`Authorization: Bearer`); the coordinator reads the user from it.
    Bearer(Token),
}

impl Auth {
    /// Who signs in: the user, when it is not the token's, and the secret.
    pub(crate) fn account(&self) -> (Option<&str>, &str) {
        match self {
            Auth::Basic(c) => (Some(&c.user), c.password.text()),
            Auth::Bearer(t) => (None, t.text()),
        }
    }
}

/// The `X-Trino-Source` of every request.
pub const SOURCE: &str = "bicraft";
/// Most retries of one request answered `429`, `502`, `503` or `504`.
const MAX_RETRIES: usize = 50;
/// The wait before such a retry (the protocol asks for 50–100 ms; `Retry-After` is capped so).
const RETRY_WAIT: Duration = Duration::from_millis(100);
/// What the client tells the coordinator it reads: dates and times of any precision. Without it
/// Trino (484, observed on 2026-12-23) rounds them to the millisecond: `11:59:59.999999` is sent as
/// `12:00:00.000`, and the last microsecond of 9999 as a date of the year 10000.
const CAPABILITIES: &str = "PARAMETRIC_DATETIME";
/// Longest wait for the coordinator to take a cancellation.
const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

/// A coordinator's address and how it is reached.
#[derive(Debug, Clone)]
pub(crate) struct Client {
    agent: ureq::Agent,
    /// `https://host:port/`
    base: String,
    /// The scheme, host (lower case) and port every `nextUri` must keep.
    origin: (String, String, u16),
    tls: bool,
    catalog: Option<String>,
    max_bytes: u64,
    timeout: Duration,
    password_over_http: bool,
}

fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

/// The scheme, host (lower case, without brackets) and port of an absolute `http(s)` URL.
pub(crate) fn origin(url: &str) -> Option<(String, String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let default = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return None;
    }
    let (host, port) = if let Some(r) = authority.strip_prefix('[') {
        let (h, tail) = r.split_once(']')?;
        let port = match tail.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if tail.is_empty() => default,
            None => return None,
        };
        (h.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse().ok()?),
            None => (authority.to_string(), default),
        }
    };
    if host.is_empty() {
        return None;
    }
    Some((scheme, host.to_ascii_lowercase(), port))
}

impl Client {
    /// A client of `host:port` (`https` when `tls`), its statements run within
    /// `settings.command_timeout`; `catalog` is sent as `X-Trino-Catalog`.
    pub(crate) fn new(
        host: &str,
        port: u16,
        tls: bool,
        catalog: Option<String>,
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
        let shown = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.to_string()
        };
        let scheme = if tls { "https" } else { "http" };
        Ok(Self {
            agent,
            base: format!("{scheme}://{shown}:{port}/"),
            origin: (scheme.to_string(), host.to_ascii_lowercase(), port),
            tls,
            catalog,
            max_bytes: settings.max_response_bytes,
            timeout: settings.command_timeout,
            password_over_http: settings.password_over_http,
        })
    }

    /// The `Authorization` header of `auth`: basic authentication when it has a password, a
    /// bearer token, only over HTTPS (unless the settings allow plain HTTP); none without a
    /// password.
    fn authorization(&self, auth: &Auth) -> Result<Option<String>, ConnectError> {
        if let Auth::Basic(c) = auth
            && c.password.text().is_empty()
        {
            return Ok(None);
        }
        if !self.tls && !self.password_over_http {
            return Err(ConnectError::new(
                ConnectErrorKind::Credentials,
                format!(
                    "Starburst: a password or access token is sent only over HTTPS, and this \
                     connection is plain HTTP ({}=0 or SSL=0); connect over HTTPS, or sign in \
                     without a password",
                    crate::ENCRYPT_ENV
                ),
            ));
        }
        Ok(Some(match auth {
            Auth::Basic(c) => format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", c.user, c.password.text()))
            ),
            Auth::Bearer(t) => format!("Bearer {}", t.text()),
        }))
    }

    fn timed_out(&self) -> ConnectError {
        net(format!(
            "Starburst: the query did not finish within its command timeout ({} s)",
            self.timeout.as_secs()
        ))
    }

    /// Runs `statement` with the role `role` set (`X-Trino-Role`), handing each row to `row` as
    /// its page arrives: the answer's columns, and the role the coordinator set if it named one
    /// (`X-Trino-Set-Role`). More than `max_rows` rows is [`ConnectErrorKind::Limit`].
    pub(crate) fn run(
        &self,
        credential: &Auth,
        role: Option<&str>,
        statement: &str,
        max_rows: usize,
        row: &mut reply::RowSink<'_>,
    ) -> Result<(Vec<RemoteColumn>, Option<String>), ConnectError> {
        let auth = self.authorization(credential)?;
        let deadline = Instant::now()
            .checked_add(self.timeout)
            .unwrap_or_else(Instant::now);
        let req = Req {
            user: match credential {
                Auth::Basic(c) => Some(c.user.as_str()),
                Auth::Bearer(_) => None,
            },
            auth: auth.as_deref(),
            bearer: matches!(credential, Auth::Bearer(_)),
            role,
            deadline,
        };
        let mut set_role: Option<String> = None;
        let mut used = 0u64;
        let mut answer = reply::Answer::new(max_rows);
        // the page being fetched, or the next one: what a cancellation names
        let mut pending: Option<String> = None;
        let result = (|| {
            let url = format!("{}v1/statement", self.base);
            let mut page = self.request(&req, &url, Some(statement), &mut used, &mut set_role)?;
            loop {
                pending.clone_from(&page.next_uri);
                if let Some(u) = &pending
                    && origin(u).as_ref() != Some(&self.origin)
                {
                    let shown: String = u.chars().take(200).collect();
                    pending = None;
                    return Err(net(format!(
                        "Starburst: the server named a next page on another address ({shown}), \
                         which is not followed"
                    )));
                }
                match answer.page(page, row)? {
                    None => return Ok(()),
                    Some(next) => page = self.request(&req, &next, None, &mut used, &mut set_role)?,
                }
            }
        })();
        match result {
            Ok(()) => Ok((answer.columns(), set_role)),
            Err(e) => {
                if let Some(u) = pending {
                    match bicraft_env::deadline::passed() {
                        true => bicraft_env::deadline::tell_stopped(|| self.cancel(&req, &u)),
                        false => self.cancel(&req, &u),
                    }
                }
                Err(e)
            }
        }
    }

    /// Asks the coordinator to stop the query whose next page is `next` (`DELETE`), waiting at
    /// most [`CANCEL_TIMEOUT`]; its answer is not read.
    fn cancel(&self, req: &Req<'_>, next: &str) {
        let mut r = self
            .agent
            .delete(next)
            .config()
            .timeout_global(Some(CANCEL_TIMEOUT))
            .build()
            .header("X-Trino-Source", SOURCE);
        if let Some(u) = req.user {
            r = r.header("X-Trino-User", u);
        }
        if let Some(a) = req.auth {
            r = r.header("Authorization", a);
        }
        let _ = r.call();
    }

    /// One page: the statement's (`POST`, with `body`) or a `nextUri`'s (`GET`).
    fn request(
        &self,
        req: &Req<'_>,
        url: &str,
        body: Option<&str>,
        used: &mut u64,
        set_role: &mut Option<String>,
    ) -> Result<reply::Page, ConnectError> {
        for _ in 0..=MAX_RETRIES {
            let remaining = req.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(self.timed_out());
            }
            let sent = match body {
                Some(sql) => {
                    let mut r = self
                        .agent
                        .post(url)
                        .config()
                        .timeout_global(Some(remaining))
                        .build()
                        .header("X-Trino-Source", SOURCE)
                        .header("X-Trino-Client-Capabilities", CAPABILITIES)
                        .header("Content-Type", "text/plain; charset=utf-8");
                    if let Some(u) = req.user {
                        r = r.header("X-Trino-User", u);
                    }
                    if let Some(c) = &self.catalog {
                        r = r.header("X-Trino-Catalog", c);
                    }
                    if let Some(role) = req.role {
                        r = r.header("X-Trino-Role", role);
                    }
                    if let Some(a) = req.auth {
                        r = r.header("Authorization", a);
                    }
                    r.send(sql)
                }
                None => {
                    let mut r = self
                        .agent
                        .get(url)
                        .config()
                        .timeout_global(Some(remaining))
                        .build()
                        .header("X-Trino-Source", SOURCE);
                    if let Some(u) = req.user {
                        r = r.header("X-Trino-User", u);
                    }
                    if let Some(a) = req.auth {
                        r = r.header("Authorization", a);
                    }
                    r.call()
                }
            };
            let resp = sent.map_err(|e| self.failed(&e))?;
            let status = resp.status().as_u16();
            if matches!(status, 429 | 502 | 503 | 504) {
                let wait = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.trim().parse::<u64>().ok())
                    .map_or(RETRY_WAIT, |s| Duration::from_secs(s).min(Duration::from_secs(1)));
                bicraft_env::deadline::sleep(
                    wait.min(req.deadline.saturating_duration_since(Instant::now())),
                );
                continue;
            }
            if let Some(v) = resp
                .headers()
                .get("x-trino-set-role")
                .and_then(|v| v.to_str().ok())
                .filter(|v| !v.is_empty() && v.len() <= 4096)
            {
                *set_role = Some(v.to_string());
            }
            let left = self.max_bytes.saturating_sub(*used);
            if status == 200 {
                let cap = left.min(reply::MAX_PAGE);
                let bytes = resp
                    .into_body()
                    .into_with_config()
                    .limit(cap)
                    .read_to_vec()
                    .map_err(|e| self.failed(&e))?;
                *used = used.saturating_add(bytes.len() as u64);
                return reply::parse(&bytes);
            }
            let text = resp
                .into_body()
                .into_with_config()
                .limit(64 << 10)
                .read_to_vec()
                .unwrap_or_default();
            if matches!(status, 401 | 403) {
                return Err(ConnectError::new(
                    ConnectErrorKind::Credentials,
                    if req.bearer {
                        format!(
                            "Starburst refused the access token (HTTP {status}); sign in again \
                             (source.sign_in {{kind: starburst}}) or enter a new token for this \
                             server (source.credentials {{kind: starburst, authentication: token}})"
                        )
                    } else {
                        format!(
                            "Starburst refused the user name or password (HTTP {status}); check the \
                             credentials entered for this server (source.credentials), else {} and {}",
                            crate::USER_ENV,
                            crate::PASSWORD_ENV
                        )
                    },
                ));
            }
            // a failed query's page with its error, else the status and the start of the text
            if let Ok(p) = reply::parse(&text)
                && let Some(e) = p.error
            {
                return Err(e);
            }
            let shown: String = String::from_utf8_lossy(&text).trim().chars().take(300).collect();
            return Err(reply::protocol(format!("HTTP {status}: {shown}")));
        }
        Err(reply::protocol(format!(
            "the server stayed busy after {MAX_RETRIES} retries"
        )))
    }

    /// A request or body error: the deadline, the byte cap or the connection.
    fn failed(&self, e: &ureq::Error) -> ConnectError {
        let text = e.to_string();
        let lower = text.to_ascii_lowercase();
        match e {
            ureq::Error::Timeout(_) => self.timed_out(),
            ureq::Error::BodyExceedsLimit(_) => ConnectError::new(
                ConnectErrorKind::Limit,
                "Starburst: the answer is larger than the connector reads",
            ),
            _ if lower.contains("timeout") || lower.contains("timed out") => self.timed_out(),
            _ => net(format!(
                "Starburst: the request to {} failed: {}",
                self.base,
                text.chars().take(300).collect::<String>()
            )),
        }
    }
}

/// What every request of one statement carries.
struct Req<'a> {
    /// `X-Trino-User`: none with a bearer token, which names the user.
    user: Option<&'a str>,
    auth: Option<&'a str>,
    bearer: bool,
    /// `X-Trino-Role`.
    role: Option<&'a str>,
    deadline: Instant,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        assert_eq!(
            origin("https://Trino.example.com/v1/statement/x/1"),
            Some(("https".into(), "trino.example.com".into(), 443))
        );
        assert_eq!(
            origin("http://127.0.0.1:8080/v1/x"),
            Some(("http".into(), "127.0.0.1".into(), 8080))
        );
        assert_eq!(
            origin("http://[::1]:8080/v1"),
            Some(("http".into(), "::1".into(), 8080))
        );
        for bad in ["ftp://x/", "http://user@x/", "http://:80/", "http://x:port/", "x"] {
            assert_eq!(origin(bad), None, "{bad}");
        }
    }
}
