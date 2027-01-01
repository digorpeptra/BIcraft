//! The BigQuery REST API v2 (Google's public reference) as the connector calls it: `GET
//! projects`, `GET projects/{p}/datasets`, `GET projects/{p}/datasets/{d}/tables` (each page
//! after page by `pageToken`), `GET projects/{p}/datasets/{d}/tables/{t}` (the schema), and a
//! query as `POST projects/{billing}/queries` (`useLegacySql: false`, `maxResults`, `timeoutMs`)
//! followed, while `jobComplete` is false and then while a `pageToken` is named, by `GET
//! projects/{p}/queries/{jobId}` (`jobs.getQueryResults`), each request with the access token
//! in `Authorization: Bearer …`.
//!
//! Every statement and every listing is bounded as a whole: one deadline (the command timeout)
//! from the first request to the last page, each request's own timeout never past it, a cap on
//! the responses read (pages and polls), on each response's bytes and on all of them. A server
//! whose page tokens never end, that never completes a job, or that sends its answer a byte at a
//! time stops at the first bound it meets. No proxy, no redirect: requests go to the API root and
//! nowhere else. The token appears in no message, log or error.
//!
//! Role: connect connector

use std::sync::Mutex;
use std::time::{Duration, Instant};

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn};
use bicraft_env::deadline::{TELL_FOR, TellStopped};
use serde_json::{Value, json};

use crate::reply::{self, Answer, RowSink};
use crate::sts::Exchange;
use crate::{Settings, Token, TokenProvider};

fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

/// The limits one statement or listing runs under.
struct Budget {
    deadline: Instant,
    pages: usize,
    bytes: u64,
    timeout: Duration,
}

impl Budget {
    /// The time left, or the error saying it ran out.
    fn left(&self) -> Result<Duration, ConnectError> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(net(format!(
                "BigQuery: the query did not finish within its CommandTimeout ({} s)",
                self.timeout.as_secs()
            )));
        }
        Ok(left)
    }
}

enum Method<'a> {
    Get,
    Post(&'a Value),
}

/// Where a source's Google access token comes from.
pub(crate) enum Auth {
    /// A Google token as given (`GoogleBigQuery.Database`).
    Google(TokenProvider),
    /// A Microsoft Entra token exchanged at Google's STS (`GoogleBigQueryAad.Database`).
    Entra(TokenProvider, Exchange),
}

/// The API as one connector call reaches it.
pub(crate) struct Client {
    agent: ureq::Agent,
    root: String,
    auth: Auth,
    /// The Google token, with when an exchanged one is to be exchanged again.
    token: Mutex<Option<(Token, Option<Instant>)>>,
    settings: Settings,
}

impl Client {
    /// A client of `settings.api_root` (already checked by [`crate::api_root`]).
    pub(crate) fn new(auth: Auth, settings: &Settings) -> Self {
        let https = settings.api_root.to_ascii_lowercase().starts_with("https://");
        let agent = bicraft_data::reach::http_agent(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .https_only(https)
                .max_redirects(0)
                .proxy(None)
                .timeout_connect(Some(settings.connect_timeout))
                .user_agent(concat!("bicraft/", env!("CARGO_PKG_VERSION")))
                .build(),
        );
        Self {
            agent,
            root: settings.api_root.clone(),
            auth,
            token: Mutex::new(None),
            settings: settings.clone(),
        }
    }

    /// The token, asked of the provider at the first request (for an Entra source, exchanged
    /// at the STS, and again when the exchanged token is about to expire).
    fn token(&self) -> Result<Token, ConnectError> {
        let mut slot = match self.token.lock() {
            Ok(t) => t,
            Err(p) => p.into_inner(),
        };
        if let Some((t, renew_at)) = slot.as_ref()
            && renew_at.is_none_or(|at| Instant::now() < at)
        {
            return Ok(t.clone());
        }
        let asked = |p: &TokenProvider| p().map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e));
        let (t, renew_at) = match &self.auth {
            Auth::Google(p) => (asked(p)?, None),
            Auth::Entra(p, exchange) => {
                let x = exchange.run(&asked(p)?)?;
                (x.token, x.renew_at)
            }
        };
        *slot = Some((t.clone(), renew_at));
        Ok(t)
    }

    /// Whose answers these are: the token the provider gives, before any exchange.
    pub(crate) fn account(&self) -> Result<String, String> {
        match &self.auth {
            Auth::Google(p) | Auth::Entra(p, _) => p().map(|t| t.text().to_string()),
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

    /// One request (`path` relative to the API root, with its query string) within `budget`, as
    /// JSON; an HTTP error status is the API's error.
    fn call(&self, method: Method<'_>, path: &str, budget: &mut Budget) -> Result<Value, ConnectError> {
        budget.pages = budget.pages.saturating_add(1);
        if budget.pages > self.settings.max_pages {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!(
                    "BigQuery: the answer takes more than {} responses",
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
        let token = self.token()?;
        let bearer = format!("Bearer {}", token.text());
        let url = format!("{}{path}", self.root);
        let sent = match method {
            Method::Get => self
                .agent
                .get(&url)
                .config()
                .timeout_global(Some(timeout))
                .build()
                .header("Authorization", &bearer)
                .header("Accept", "application/json")
                .call(),
            Method::Post(body) => self
                .agent
                .post(&url)
                .config()
                .timeout_global(Some(timeout))
                .build()
                .header("Authorization", &bearer)
                .header("Accept", "application/json")
                .header("Content-Type", "application/json")
                .send(body.to_string()),
        };
        let redact = |t: String| bicraft_data::remote_sql::redact(t, Some(token.text()));
        let failed = |e: ureq::Error| match e {
            ureq::Error::Timeout(_) => net(format!(
                "BigQuery: the query did not finish within its CommandTimeout ({} s)",
                budget.timeout.as_secs()
            )),
            ureq::Error::BodyExceedsLimit(_) => too_large(),
            e => net(redact(format!(
                "BigQuery: the request to {} failed: {}",
                self.root,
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

    /// Every item of a listing (`path` without a query string), page after page.
    fn list(&self, path: &str, key: &str, max: usize) -> Result<Vec<Value>, ConnectError> {
        let mut budget = self.budget();
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut p = format!("{path}?maxResults=1000");
            if let Some(t) = &token {
                p.push_str("&pageToken=");
                p.push_str(&bicraft_env::encode::url_part(t));
            }
            let v = self.call(Method::Get, &p, &mut budget)?;
            let (items, next) = reply::listing(&v, key)?;
            for i in items {
                if out.len() >= max {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("BigQuery: more than {max} {key}"),
                    ));
                }
                out.push(i);
            }
            match next {
                Some(n) => token = Some(n),
                None => return Ok(out),
            }
        }
    }

    /// The projects the token can list.
    pub(crate) fn projects(&self, max: usize) -> Result<Vec<String>, ConnectError> {
        Ok(self
            .list("projects", "projects", max)?
            .iter()
            .filter_map(|i| {
                reply::item_name(i, "/projectReference/projectId").or_else(|| reply::item_name(i, "/id"))
            })
            .collect())
    }

    /// The datasets of `project`.
    pub(crate) fn datasets(&self, project: &str, max: usize) -> Result<Vec<String>, ConnectError> {
        Ok(self
            .list(
                &format!("projects/{}/datasets", bicraft_env::encode::url_part(project)),
                "datasets",
                max,
            )?
            .iter()
            .filter_map(|i| reply::item_name(i, "/datasetReference/datasetId"))
            .collect())
    }

    /// The tables of `project.dataset`, each with whether it is a view (`VIEW`,
    /// `MATERIALIZED_VIEW`).
    pub(crate) fn tables(
        &self,
        project: &str,
        dataset: &str,
        max: usize,
    ) -> Result<Vec<(String, bool)>, ConnectError> {
        Ok(self
            .list(
                &format!(
                    "projects/{}/datasets/{}/tables",
                    bicraft_env::encode::url_part(project),
                    bicraft_env::encode::url_part(dataset)
                ),
                "tables",
                max,
            )?
            .iter()
            .filter_map(|i| {
                let name = reply::item_name(i, "/tableReference/tableId")?;
                let view = i
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.ends_with("VIEW"));
                Some((name, view))
            })
            .collect())
    }

    /// The columns of `project.dataset.table`, from its schema (`tables.get`).
    pub(crate) fn table_columns(
        &self,
        project: &str,
        dataset: &str,
        table: &str,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        let mut budget = self.budget();
        let v = self.call(
            Method::Get,
            &format!(
                "projects/{}/datasets/{}/tables/{}",
                bicraft_env::encode::url_part(project),
                bicraft_env::encode::url_part(dataset),
                bicraft_env::encode::url_part(table)
            ),
            &mut budget,
        )?;
        let fields =
            crate::types::fields(v.get("schema").unwrap_or(&Value::Null)).map_err(reply::protocol)?;
        Ok(fields.iter().map(crate::types::column).collect())
    }

    /// Runs `sql` in the billing project `project`, handing each row to `row` as its page
    /// arrives: the answer's columns. More than `max_rows` rows is [`ConnectErrorKind::Limit`].
    pub(crate) fn query(
        &self,
        project: &str,
        sql: &str,
        max_rows: usize,
        row: &mut RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        let mut budget = self.budget();
        let page_rows = self.settings.page_rows.max(1);
        // how long the API may hold one request open waiting for the job (at most 10 s)
        let wait = |b: &Budget| -> Result<u128, ConnectError> {
            Ok(b.left()?
                .min(self.settings.request_timeout)
                .min(Duration::from_secs(10))
                .as_millis())
        };
        let body = json!({
            "query": sql,
            "useLegacySql": false,
            "maxResults": page_rows,
            "timeoutMs": wait(&budget)?,
            // (else a TIMESTAMP comes as a double of seconds, which loses digits in far years)
            "formatOptions": {"useInt64Timestamp": true},
        });
        let first = self.call(
            Method::Post(&body),
            &format!("projects/{}/queries", bicraft_env::encode::url_part(project)),
            &mut budget,
        )?;
        let mut page = reply::page(first)?;
        let mut answer = Answer::default();
        let mut poll = self.settings.poll_initial;
        let job = page.job.clone();
        // (a job nobody waits for is not run to its end)
        let _stopped = TellStopped::new(|| {
            let Some(job) = &job else { return };
            let mut p = format!(
                "projects/{}/jobs/{}/cancel",
                bicraft_env::encode::url_part(if job.project.is_empty() {
                    project
                } else {
                    &job.project
                }),
                bicraft_env::encode::url_part(&job.id)
            );
            if let Some(l) = &job.location {
                p.push_str("?location=");
                p.push_str(&bicraft_env::encode::url_part(l));
            }
            let mut budget = Budget {
                deadline: Instant::now() + TELL_FOR,
                pages: 1,
                bytes: 1 << 20,
                timeout: TELL_FOR,
            };
            let _ = self.call(Method::Post(&json!({})), &p, &mut budget);
        });
        loop {
            let mut token = None;
            if page.complete {
                token = page.page_token.take();
                answer.take(page, max_rows, row)?;
                if token.is_none() {
                    return Ok(answer.columns());
                }
            } else {
                // not complete yet: wait a little, within the deadline
                bicraft_env::deadline::sleep(poll.min(budget.left()?));
                poll = poll.saturating_mul(2).min(self.settings.poll_max);
            }
            let job = job
                .as_ref()
                .ok_or_else(|| reply::protocol("an incomplete or paged query names no job"))?;
            let mut p = format!(
                "projects/{}/queries/{}?maxResults={page_rows}&formatOptions.useInt64Timestamp=true&timeoutMs={}",
                bicraft_env::encode::url_part(if job.project.is_empty() {
                    project
                } else {
                    &job.project
                }),
                bicraft_env::encode::url_part(&job.id),
                wait(&budget)?
            );
            if let Some(l) = &job.location {
                p.push_str("&location=");
                p.push_str(&bicraft_env::encode::url_part(l));
            }
            if let Some(t) = token {
                p.push_str("&pageToken=");
                p.push_str(&bicraft_env::encode::url_part(&t));
            }
            page = reply::page(self.call(Method::Get, &p, &mut budget)?)?;
        }
    }
}

fn too_large() -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Limit,
        "BigQuery: the answer is larger than the connector reads",
    )
}
