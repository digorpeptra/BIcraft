//! One Salesforce org over its REST API, as Salesforce's public developer documentation describes
//! it: the instance is found with the OAuth userinfo endpoint of the login URL
//! (`GET <login>/services/oauth2/userinfo`, whose `urls.rest` names it), then every request goes
//! to that instance under `/services/data/v<ApiVersion>/`: the global describe (`sobjects/`), an
//! object's describe (`sobjects/<name>/describe/`), a SOQL query (`query/?q=…`, then each page's
//! `nextRecordsUrl` with `Sforce-Query-Options: batchSize=…`), a report's describe and its
//! synchronous run (`analytics/reports/<id>/describe`, `analytics/reports/<id>?includeDetails=true`),
//! each request with the access token in `Authorization: Bearer …`.
//!
//! Every read is bounded as a whole: one deadline (the `Timeout` option, else the command
//! timeout) from its first request to its last page, each request's own timeout never past it, a
//! cap on the responses read, on each response's bytes and on all of them. A server whose pages
//! never end or that sends its answer a byte at a time stops at the first bound it meets. No
//! proxy, no redirect: requests go to the login URL and to the instance it names, over HTTPS
//! (plain HTTP only between loopback addresses, for tests). The token appears in no message, log
//! or error.
//!
//! Role: connect connector

use std::sync::Mutex;
use std::time::{Duration, Instant};

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteValue};
use serde_json::Value;

use crate::reply::{self, PRODUCT};
use crate::{Settings, Token, TokenProvider, types};

fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

/// `text` as a URL query component.
pub(crate) fn encode(text: &str) -> String {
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

/// The limits one read runs under.
struct Budget {
    deadline: Instant,
    pages: usize,
    bytes: u64,
    timeout: Duration,
}

impl Budget {
    fn left(&self) -> Result<Duration, ConnectError> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(net(format!(
                "{PRODUCT}: the request did not finish within its timeout ({} s)",
                self.timeout.as_secs()
            )));
        }
        Ok(left)
    }
}

/// The org as one connector call reaches it.
pub(crate) struct Client {
    agent: ureq::Agent,
    /// The login URL's origin (`https://login.salesforce.com`).
    login: String,
    /// `/services/data/v<ApiVersion>/`.
    base: String,
    provider: TokenProvider,
    /// The token and the instance's origin, found at the first request.
    session: Mutex<Option<(Token, String)>>,
    settings: Settings,
}

fn too_large() -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Limit,
        format!("{PRODUCT}: the answer is larger than the connector reads"),
    )
}

impl Client {
    /// A client of the org behind `login` (already checked by [`crate::login_url`]).
    pub(crate) fn new(provider: TokenProvider, login: &str, api_version: &str, settings: &Settings) -> Self {
        let agent = bicraft_data::reach::http_agent(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .max_redirects(0)
                .proxy(None)
                .timeout_connect(Some(settings.connect_timeout))
                .user_agent(concat!("bicraft/", env!("CARGO_PKG_VERSION")))
                .build(),
        );
        Self {
            agent,
            login: login.to_string(),
            base: format!("/services/data/v{api_version}/"),
            provider,
            session: Mutex::new(None),
            settings: settings.clone(),
        }
    }

    fn budget(&self) -> Budget {
        Budget {
            deadline: Instant::now() + self.settings.command_timeout,
            pages: 0,
            bytes: 0,
            timeout: self.settings.command_timeout,
        }
    }

    /// Whether the login URL is a loopback `http` URL (a test server), so its instance may be one.
    fn loopback(&self) -> bool {
        self.login.starts_with("http://")
    }

    /// One `GET` of `url` within `budget`, as JSON; an HTTP error status is the API's error.
    fn get(&self, url: &str, token: &Token, budget: &mut Budget) -> Result<Value, ConnectError> {
        budget.pages = budget.pages.saturating_add(1);
        if budget.pages > self.settings.max_pages {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!(
                    "{PRODUCT}: the answer takes more than {} responses",
                    self.settings.max_pages
                ),
            ));
        }
        let timeout = budget.left()?.min(self.settings.request_timeout);
        let room = self.settings.max_total_bytes.saturating_sub(budget.bytes);
        if room == 0 {
            return Err(too_large());
        }
        let limit = self.settings.max_response_bytes.min(room);
        let sent = self
            .agent
            .get(url)
            .config()
            .timeout_global(Some(timeout))
            .https_only(!self.loopback())
            .build()
            .header("Authorization", &format!("Bearer {}", token.text()))
            .header("Accept", "application/json")
            .header(
                "Sforce-Query-Options",
                &format!("batchSize={}", self.settings.batch_size.clamp(200, 2000)),
            )
            .call();
        let redact = |t: String| bicraft_data::remote_sql::redact(t, Some(token.text()));
        let failed = |e: ureq::Error| match e {
            ureq::Error::Timeout(_) => net(format!(
                "{PRODUCT}: the request did not finish within its timeout ({} s)",
                budget.timeout.as_secs()
            )),
            ureq::Error::BodyExceedsLimit(_) => too_large(),
            e => net(redact(format!(
                "{PRODUCT}: the request to {} failed: {}",
                url.split('?').next().unwrap_or(""),
                e.to_string().chars().take(300).collect::<String>()
            ))),
        };
        let resp = sent.map_err(failed)?;
        let status = resp.status().as_u16();
        let bytes = resp
            .into_body()
            .into_with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(failed)?;
        budget.bytes = budget
            .bytes
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        if !(200..300).contains(&status) {
            let mut e = reply::api_error(status, &bytes);
            e.message = redact(e.message);
            return Err(e);
        }
        reply::json(&bytes)
    }

    /// The token and the instance, asked of the provider and the userinfo endpoint at the first
    /// request.
    fn session(&self, budget: &mut Budget) -> Result<(Token, String), ConnectError> {
        let mut slot = match self.session.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        };
        if let Some(s) = slot.as_ref() {
            return Ok(s.clone());
        }
        let token =
            (self.provider)(&self.login).map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?;
        let info = self.get(
            &format!("{}/services/oauth2/userinfo", self.login),
            &token,
            budget,
        )?;
        let instance = reply::instance(&info, self.loopback())?;
        *slot = Some((token.clone(), instance.clone()));
        Ok((token, instance))
    }

    /// A `GET` of `path` (under `/services/data/v<ApiVersion>/`, with its query string) on the
    /// instance.
    fn call(&self, path: &str, budget: &mut Budget) -> Result<Value, ConnectError> {
        let (token, instance) = self.session(budget)?;
        self.get(&format!("{instance}{}{path}", self.base), &token, budget)
    }

    /// The queryable objects of the org (the global describe).
    pub(crate) fn objects(&self) -> Result<Vec<String>, ConnectError> {
        let mut budget = self.budget();
        reply::sobjects(&self.call("sobjects/", &mut budget)?)
    }

    /// The fields of object `name` (its describe).
    pub(crate) fn fields(&self, name: &str) -> Result<Vec<reply::Field>, ConnectError> {
        let mut budget = self.budget();
        reply::fields(&self.call(&format!("sobjects/{}/describe/", encode(name)), &mut budget)?)
    }

    /// Runs `soql`, handing each record to `record` as its page arrives, page after page by
    /// `nextRecordsUrl`.
    pub(crate) fn query(
        &self,
        soql: &str,
        record: &mut dyn FnMut(&Value) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let mut budget = self.budget();
        let mut page = reply::page(self.call(&format!("query/?q={}", encode(soql)), &mut budget)?)?;
        loop {
            for r in &page.records {
                record(r)?;
            }
            let Some(next) = page.next.take() else {
                return Ok(());
            };
            let (token, instance) = self.session(&mut budget)?;
            page = reply::page(self.get(&format!("{instance}{next}"), &token, &mut budget)?)?;
        }
    }

    /// The rows of `soql` as `columns`, at most `max_rows` (more is [`ConnectErrorKind::Limit`]).
    pub(crate) fn query_rows(
        &self,
        soql: &str,
        columns: &[RemoteColumn],
        max_rows: usize,
        row: &mut dyn FnMut(Vec<RemoteValue>) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let mut n = 0usize;
        self.query(soql, &mut |rec| {
            if n >= max_rows {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{PRODUCT}: more than {max_rows} rows"),
                ));
            }
            n += 1;
            row(reply::record_row(rec, columns)?)
        })
    }

    /// The reports of the org (`SELECT Id, Name FROM Report`), as (id, name), at most `max`.
    pub(crate) fn reports(&self, max: usize) -> Result<Vec<(String, String)>, ConnectError> {
        let mut out = Vec::new();
        let cols = [types::column("Id", "id"), types::column("Name", "string")];
        self.query_rows(
            "SELECT Id, Name FROM Report ORDER BY Name",
            &cols,
            max,
            &mut |r| {
                if let [RemoteValue::Text(id), RemoteValue::Text(name)] = r.as_slice()
                    && reply::record_id(id)
                {
                    out.push((id.clone(), name.clone()));
                }
                Ok(())
            },
        )?;
        Ok(out)
    }

    /// A report's describe.
    pub(crate) fn report_describe(&self, id: &str) -> Result<Value, ConnectError> {
        let mut budget = self.budget();
        self.call(&format!("analytics/reports/{}/describe", encode(id)), &mut budget)
    }

    /// A report's synchronous run with its detail rows.
    pub(crate) fn report_run(&self, id: &str) -> Result<Value, ConnectError> {
        let mut budget = self.budget();
        self.call(
            &format!("analytics/reports/{}?includeDetails=true", encode(id)),
            &mut budget,
        )
    }
}
