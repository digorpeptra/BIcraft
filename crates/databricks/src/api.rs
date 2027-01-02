//! The Databricks SQL Statement Execution API (REST, `/api/2.0/sql/statements`), as documented
//! publicly by Databricks ("Statement Execution API", API reference *Statement Execution*).
//!
//! One statement: `POST /api/2.0/sql/statements/` with the SQL, the warehouse id, named
//! parameters, a `format` and a `disposition` ([`Way`]), `wait_timeout` and `on_wait_timeout:
//! CONTINUE`; while the state is `PENDING` or `RUNNING`, `GET /api/2.0/sql/statements/{id}` with
//! a growing interval (then `POST …/cancel` when the overall wait is exceeded or the command cancelled, even
//! before the first answer gave the id); on `SUCCEEDED`,
//! the first chunk is in the response and the others come from `GET
//! /api/2.0/sql/statements/{id}/result/chunks/{n}`, in any order. `FAILED` carries `status.error
//! {error_code, message}`.
//!
//! Requests go to the workspace host the query names and nowhere else: no redirect. The only
//! exception is `EXTERNAL_LINKS`, off by default: its presigned cloud-storage URLs are fetched by
//! [`crate::links`], without the token. The token is read once, only when the first request is
//! made, and appears in no message, log or error.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bicraft_data::connect::{ColumnChunks, ConnectError, ConnectErrorKind, RemoteColumn, RemoteRows};
use bicraft_env::deadline::{self, TellStopped};
use serde_json::{Value, json};

use crate::arrow::{self, Kept};
use crate::links::{self, Fail, Links, Stop};
use crate::sql::Statement;
use crate::{Settings, Token, TokenCell, types};

/// Most chunks read for one statement.
const MAX_CHUNKS: usize = 1_000_000;

fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message)
}

/// How a statement's rows are asked for. `ARROW_STREAM` comes with `EXTERNAL_LINKS` only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Way {
    /// Files of Arrow in the workspace's storage.
    Arrow = 0,
    /// Files of JSON there.
    JsonFiles = 1,
    /// JSON in the workspace's own answers (at most 25 MiB a statement).
    Inline = 2,
}

impl Way {
    fn asked(self) -> (&'static str, &'static str) {
        match self {
            Way::Arrow => ("ARROW_STREAM", "EXTERNAL_LINKS"),
            Way::JsonFiles => ("JSON_ARRAY", "EXTERNAL_LINKS"),
            Way::Inline => ("JSON_ARRAY", "INLINE"),
        }
    }

    fn next(self) -> Way {
        match self {
            Way::Arrow => Way::JsonFiles,
            _ => Way::Inline,
        }
    }
}

/// Where the rows of a statement go.
pub(crate) struct Rows<'a, 'c> {
    to: To<'a, 'c>,
    /// Whether some were handed over (the statement cannot run again then).
    begun: bool,
}

enum To<'a, 'c> {
    /// As values, a chunk at a time.
    Values(&'a mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>),
    /// Each value into its column.
    Columns(&'a mut ColumnChunks<'c>),
}

impl<'a, 'c> Rows<'a, 'c> {
    pub(crate) fn values(to: &'a mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>) -> Self {
        Rows {
            to: To::Values(to),
            begun: false,
        }
    }

    pub(crate) fn columns(to: &'a mut ColumnChunks<'c>) -> Self {
        Rows {
            to: To::Columns(to),
            begun: false,
        }
    }

    fn give(&mut self, rows: RemoteRows) -> Result<(), ConnectError> {
        self.begun = true;
        match &mut self.to {
            To::Values(f) => f(rows),
            To::Columns(c) => c.rows(rows),
        }
    }
}

/// A refused API call: its HTTP status, when it had an answer.
struct Refusal {
    status: Option<u16>,
    error: ConnectError,
}

impl From<ConnectError> for Refusal {
    fn from(error: ConnectError) -> Self {
        Refusal { status: None, error }
    }
}

/// A statement that succeeded.
struct Done {
    id: String,
    resp: Value,
    /// When its result is no longer read.
    deadline: Instant,
}

/// The rows of one statement, as the API returns them (values still JSON).
pub(crate) struct Answer {
    pub columns: Vec<RemoteColumn>,
    pub rows: Vec<Vec<Value>>,
}

/// One executed statement, for the caller's report (SQL text and parameter values, never a
/// credential).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Executed {
    pub host: String,
    pub sql: String,
    pub rows: usize,
    pub millis: u64,
}

pub(crate) struct Client {
    pub host: String,
    base: String,
    warehouse_id: String,
    agent: ureq::Agent,
    links: Links,
    /// The first [`Way`] the workspace did not refuse yet.
    way: AtomicU8,
    token: TokenCell,
    settings: Settings,
    log: Arc<Mutex<Vec<Executed>>>,
}

fn cancel_path(id: &str) -> String {
    format!("/api/2.0/sql/statements/{id}/cancel")
}

enum Method {
    Get,
    Post,
}

fn agent(https_only: bool, settings: &Settings) -> ureq::Agent {
    bicraft_data::reach::http_agent(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .https_only(https_only)
            .max_redirects(0)
            .proxy(None)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_global(Some(settings.request_timeout))
            .user_agent(concat!("bicraft/", env!("CARGO_PKG_VERSION")))
            .build(),
    )
}

impl Client {
    pub(crate) fn new(
        host: String,
        base: String,
        warehouse_id: String,
        loopback_http: bool,
        token: TokenCell,
        settings: Settings,
        log: Arc<Mutex<Vec<Executed>>>,
    ) -> Self {
        Self {
            agent: agent(!loopback_http, &settings),
            links: Links {
                agent: agent(!loopback_http, &settings),
                loopback_http,
            },
            way: AtomicU8::new(0),
            host,
            base,
            warehouse_id,
            token,
            settings,
            log,
        }
    }

    /// The token the requests are signed with.
    pub(crate) fn token(&self) -> Result<Token, ConnectError> {
        self.token.get(&self.host)
    }

    /// `text` with the token, should it ever appear, replaced.
    fn redact(&self, text: String) -> String {
        let token = self.token.peek(&self.host);
        bicraft_data::remote_sql::redact(text, token.as_ref().map(|t| &*t.0))
    }

    /// One API call with retries (HTTP 429/5xx, transport errors), as JSON.
    fn call(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, ConnectError> {
        self.request(method, path, body).map_err(|r| r.error)
    }

    fn request(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, Refusal> {
        self.request_while(method, path, body, false, &|| true)
    }

    /// [`Client::request`], which is not tried again once `wanted` says no, nor, `once`, when the workspace may have
    /// done what was asked: its API has no key by which it would know the same request.
    fn request_while(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        once: bool,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Value, Refusal> {
        let url = format!("{}{path}", self.base);
        let token = self.token()?;
        let bearer = format!("Bearer {}", token.0);
        let mut delay = self.settings.retry_delay;
        let mut attempt = 0u32;
        loop {
            attempt = attempt.saturating_add(1);
            if attempt > 1 && !wanted() {
                return Err(net(format!("Databricks {}: {}", self.host, deadline::CANCELLED)).into());
            }
            let last = attempt > self.settings.retries;
            let sent = match (&method, body) {
                (Method::Post, Some(b)) => self
                    .agent
                    .post(&url)
                    .header("Authorization", &bearer)
                    .header("Content-Type", "application/json")
                    .header("Accept", "application/json")
                    .send(b.to_string()),
                (Method::Post, None) => self
                    .agent
                    .post(&url)
                    .header("Authorization", &bearer)
                    .header("Accept", "application/json")
                    .send_empty(),
                (Method::Get, _) => self
                    .agent
                    .get(&url)
                    .header("Authorization", &bearer)
                    .header("Accept", "application/json")
                    .call(),
            };
            let resp = match sent {
                Ok(r) => r,
                Err(ref e)
                    if !last
                        && (!once
                            || matches!(e, ureq::Error::HostNotFound | ureq::Error::ConnectionFailed)) =>
                {
                    deadline::sleep(delay);
                    delay = delay.saturating_mul(2);
                    continue;
                }
                Err(e) => {
                    let unsure = if once { MAY_HAVE_RUN } else { "" };
                    let why = format!("Databricks {}: request to {url} failed: {e}{unsure}", self.host);
                    return Err(net(self.redact(why)).into());
                }
            };
            let status = resp.status().as_u16();
            let retry_after = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok());
            let bytes = resp
                .into_body()
                .into_with_config()
                .limit(self.settings.max_response_bytes)
                .read_to_vec()
                .map_err(|e| {
                    net(self.redact(format!(
                        "Databricks {}: reading the response of {url} failed: {e}",
                        self.host
                    )))
                })?;
            let parsed: Option<Value> = serde_json::from_slice(&bytes).ok();
            let api_message = || {
                let p = parsed.as_ref();
                let code = p
                    .and_then(|v| v.get("error_code"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let msg = p
                    .and_then(|v| v.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                self.redact(match (code.is_empty(), msg.is_empty()) {
                    (true, true) => String::new(),
                    (false, true) => format!(": {code}"),
                    (true, false) => format!(": {msg}"),
                    (false, false) => format!(": {code}: {msg}"),
                })
            };
            let refused = |error: ConnectError| {
                Err(Refusal {
                    status: Some(status),
                    error,
                })
            };
            match status {
                200..=299 => {
                    return parsed.ok_or_else(|| {
                        net(format!("Databricks {}: {url} did not return JSON", self.host)).into()
                    });
                }
                401 => {
                    return refused(ConnectError::new(
                        ConnectErrorKind::Credentials,
                        format!(
                            "Databricks {} refused the credentials (HTTP 401{}); check the token entered for \
                             this host (source.credentials), else in BICRAFT_DATABRICKS_TOKEN",
                            self.host,
                            api_message()
                        ),
                    ));
                }
                403 => {
                    return refused(ConnectError::new(
                        ConnectErrorKind::Credentials,
                        format!(
                            "Databricks {}: permission denied (HTTP 403{})",
                            self.host,
                            api_message()
                        ),
                    ));
                }
                429 | 500 | 502 | 503 | 504 if !last && (!once || status == 429) => {
                    let wait = retry_after
                        .map(|s| Duration::from_secs(s.min(60)))
                        .unwrap_or(delay)
                        .max(self.settings.retry_delay);
                    deadline::sleep(wait);
                    delay = delay.saturating_mul(2);
                }
                _ => {
                    let unsure = if once && status >= 500 { MAY_HAVE_RUN } else { "" };
                    return refused(net(format!(
                        "Databricks {}: HTTP {status} from {path}{}{unsure}",
                        self.host,
                        api_message()
                    )));
                }
            }
        }
    }

    /// The rows of `st` as the workspace's own answers give them; at most `max_rows` (listings,
    /// a table's columns).
    pub(crate) fn run(self: &Arc<Self>, st: &Statement, max_rows: usize) -> Result<Answer, ConnectError> {
        let started = Instant::now();
        let done = self.execute(st, Way::Inline).map_err(|r| r.error)?;
        let columns = result_columns(&self.host, &done.resp)?;
        let rows = self.json_rows(&done, max_rows).map_err(|f| self.told(f))?;
        self.log(st, rows.len(), started);
        Ok(Answer { columns, rows })
    }

    /// Runs `st` and writes its rows to `out`, at most `max_rows`. When external links are
    /// allowed they are Arrow files, unless `few` says the result is small: then in the
    /// workspace's answer, and as files when that fails. A workspace, a storage or a type that
    /// does not go with a [`Way`] makes the statement run again in the next one, which can only
    /// happen before the first row is handed over.
    pub(crate) fn fetch(
        self: &Arc<Self>,
        st: &Statement,
        few: bool,
        max_rows: usize,
        out: &mut Rows<'_, '_>,
    ) -> Result<(), ConnectError> {
        // (a few rows at most; a second way would run it a second time)
        if st.may_write() {
            return self
                .attempt(st, Way::Inline, max_rows, out)
                .map_err(|f| self.told(f));
        }
        let first = match self.way.load(Ordering::Relaxed) {
            _ if !self.settings.external_links => Way::Inline,
            0 => Way::Arrow,
            1 => Way::JsonFiles,
            _ => Way::Inline,
        };
        if few && first != Way::Inline {
            // over the 25 MiB of an answer the statement fails, or is told cut short
            match self.attempt(st, Way::Inline, max_rows, out) {
                Err(Fail::Error(e))
                    if !out.begun
                        && matches!(e.kind, ConnectErrorKind::DataSource | ConnectErrorKind::Limit) => {}
                r => return r.map_err(|f| self.told(f)),
            }
        }
        let mut way = first;
        let mut refused: Option<Way> = None;
        let mut why = String::new();
        loop {
            let (next, told) = match self.attempt(st, way, max_rows, out) {
                Ok(()) => {
                    if let Some(w) = refused {
                        self.way.fetch_max(w as u8, Ordering::Relaxed);
                    }
                    return Ok(());
                }
                Err(Fail::Refused(told)) if way != Way::Inline && !out.begun => {
                    if told.starts_with(NOT_THIS_WAY) {
                        refused = Some(way.next());
                        (way.next(), told)
                    } else {
                        // a storage that refuses its links refuses every format's; not
                        // remembered, it may only be away for now
                        (Way::Inline, told)
                    }
                }
                Err(Fail::Shape(told)) if way == Way::Arrow && !out.begun => (Way::JsonFiles, told),
                Err(f) => {
                    let mut e = self.told(f);
                    if over_inline(&e.message) {
                        e = self.too_large();
                    }
                    if !why.is_empty() {
                        e.message = format!("{} (first asked as result files: {why})", e.message);
                    }
                    return Err(e);
                }
            };
            way = next;
            if !why.is_empty() {
                why.push_str("; ");
            }
            why.push_str(&told);
        }
    }

    fn told(&self, f: Fail) -> ConnectError {
        match f {
            Fail::Error(e) => e,
            Fail::Refused(m) | Fail::Shape(m) => net(format!("Databricks {}: {m}", self.host)),
        }
    }

    /// What a result over the limit of the workspace's own answers says when its files may not, or cannot, be
    /// read.
    fn too_large(&self) -> ConnectError {
        if self.settings.external_links {
            let host = &self.host;
            return ConnectError::new(
                ConnectErrorKind::Limit,
                format!(
                    "Databricks {host}: the result is over the 25 MB sent in an answer, and its files were not read"
                ),
            );
        }
        ConnectError::new(
            ConnectErrorKind::Limit,
            format!(
                "Databricks {}: the result is over the 25 MB the workspace sends in its own answers. Allow large \
                 results through its cloud storage (external_links): the rows then come from there, by links that \
                 hold a few minutes",
                self.host
            ),
        )
    }

    /// Runs `st` in one way and hands its rows over.
    fn attempt(
        self: &Arc<Self>,
        st: &Statement,
        way: Way,
        max_rows: usize,
        out: &mut Rows<'_, '_>,
    ) -> Result<(), Fail> {
        let started = Instant::now();
        let done = self.execute(st, way).map_err(|r| {
            let of_the_way = match r.status {
                Some(s) => matches!(s, 400 | 403 | 422 | 501),
                None => {
                    r.error.kind == ConnectErrorKind::DataSource
                        && ["EXTERNAL_LINKS", "ARROW_STREAM"]
                            .iter()
                            .any(|w| r.error.message.contains(w) && !st.sql.contains(w))
                }
            };
            if way != Way::Inline && of_the_way {
                Fail::Refused(format!("{NOT_THIS_WAY}{}", r.error.message))
            } else {
                Fail::Error(r.error)
            }
        })?;
        let columns = result_columns(&self.host, &done.resp)?;
        let rows = if is_arrow(&done.resp) {
            self.arrow_rows(&done, columns, max_rows, out)?
        } else if let Some(files) = self.json_files(&done, max_rows)? {
            self.json_files_rows(&done, &files, columns, max_rows, out)?
        } else {
            let rows = self.json_rows(&done, max_rows)?;
            let count = rows.len();
            out.give(typed_rows(Answer { columns, rows })?)?;
            count
        };
        self.log(st, rows, started);
        Ok(())
    }

    /// Asks for a statement to be run; its first answer, which gives its id. That may take as long as the
    /// server waits for the statement's end (`wait_timeout`), and one started there costs as long as it runs:
    /// when the command ends meanwhile nobody waits here any more, and the statement is cancelled as soon as
    /// its id comes.
    fn submit(self: &Arc<Self>, body: Value, once: bool) -> Result<Value, Refusal> {
        const PATH: &str = "/api/2.0/sql/statements/";
        let (client, late) = (Arc::clone(self), Arc::clone(self));
        deadline::asked(
            "bicraft-submit",
            move |wanted| client.request_while(Method::Post, PATH, Some(&body), once, wanted),
            move |first| {
                if let Ok(resp) = first
                    && let Ok(id) = late.statement_id(&resp)
                {
                    let _ = late.call(Method::Post, &cancel_path(&id), None);
                }
            },
        )
        .map_err(|e| self.ended(&e))?
    }

    fn ended(&self, why: &std::io::Error) -> ConnectError {
        net(format!("Databricks {}: {why}", self.host))
    }

    /// The id of the statement `resp` answers for.
    fn statement_id(&self, resp: &Value) -> Result<String, ConnectError> {
        let id = resp.get("statement_id").and_then(Value::as_str).ok_or_else(|| {
            net(format!(
                "Databricks {}: the API returned no statement_id",
                self.host
            ))
        })?;
        if !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(net(format!("Databricks {}: unexpected statement id", self.host)));
        }
        Ok(id.to_string())
    }

    /// Runs `st` until it succeeds.
    fn execute(self: &Arc<Self>, st: &Statement, way: Way) -> Result<Done, Refusal> {
        let started = Instant::now();
        let (format, disposition) = way.asked();
        let mut body = json!({
            "statement": st.sql,
            "warehouse_id": self.warehouse_id,
            "parameters": st.parameters,
            "format": format,
            "disposition": disposition,
            "wait_timeout": format!("{}s", self.settings.wait_timeout_s),
            "on_wait_timeout": "CONTINUE",
        });
        if let Some(c) = &st.catalog {
            body["catalog"] = json!(c);
        }
        if let Some(s) = &st.schema {
            body["schema"] = json!(s);
        }
        let mut resp = self.submit(body, st.may_write())?;
        let id = self.statement_id(&resp)?;
        let until = started + self.settings.max_wait;
        let cancel = cancel_path(&id);
        // (its warehouse does not go on for nobody)
        let _stopped = TellStopped::new(|| {
            let _ = self.call(Method::Post, &cancel, None);
        });
        let mut poll = self.settings.poll_initial;
        loop {
            let state = resp
                .pointer("/status/state")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            match state.as_str() {
                "SUCCEEDED" => break,
                "PENDING" | "RUNNING" => {
                    if Instant::now() >= until {
                        let _ = self.call(Method::Post, &cancel, None);
                        return Err(net(format!(
                            "Databricks {}: the statement did not finish within {} s (cancelled)",
                            self.host,
                            self.settings.max_wait.as_secs()
                        ))
                        .into());
                    }
                    deadline::sleep(poll);
                    poll = poll.saturating_mul(2).min(self.settings.poll_max);
                    resp = self.call(Method::Get, &format!("/api/2.0/sql/statements/{id}"), None)?;
                }
                "FAILED" => {
                    let e = resp.pointer("/status/error");
                    let code = e
                        .and_then(|e| e.get("error_code"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let msg = e
                        .and_then(|e| e.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    return Err(ConnectError::new(
                        ConnectErrorKind::DataSource,
                        self.redact(format!(
                            "Databricks: {code}{}{msg}",
                            if code.is_empty() { "" } else { ": " }
                        )),
                    )
                    .into());
                }
                other => {
                    return Err(net(format!(
                        "Databricks {}: the statement ended in state `{other}`",
                        self.host
                    ))
                    .into());
                }
            }
        }
        Ok(Done {
            id,
            resp,
            // the files of a large result outlast the statement; the API keeps them an hour
            deadline: match way {
                Way::Inline => until,
                _ => Instant::now() + self.settings.files_wait,
            },
        })
    }

    fn in_time(&self, done: &Done) -> Result<(), ConnectError> {
        if Instant::now() >= done.deadline {
            return Err(net(format!(
                "Databricks {}: the result was not read within its time",
                self.host
            )));
        }
        Ok(())
    }

    fn chunk(&self, done: &Done, n: u64) -> Result<Value, ConnectError> {
        self.in_time(done)?;
        let path = format!("/api/2.0/sql/statements/{}/result/chunks/{n}", done.id);
        self.call(Method::Get, &path, None)
    }

    /// The bytes of chunk `n`'s file, from the link already given for it, if any.
    fn file(&self, done: &Done, n: u64, link: Option<Value>, stop: &Stop) -> Result<Vec<u8>, Fail> {
        let again = || {
            let chunk = self.chunk(done, n)?;
            link_of(&chunk, n)
                .cloned()
                .ok_or_else(|| net(format!("Databricks {}: chunk {n} has no link", self.host)))
        };
        self.in_time(done)?;
        let link = match link {
            Some(l) => l,
            None => again()?,
        };
        let token = self.token.peek(&self.host);
        self.links
            .file(link, &self.settings, token.as_ref(), stop, &again)
    }

    fn json_rows(&self, done: &Done, max_rows: usize) -> Result<Vec<Vec<Value>>, Fail> {
        let first = done.resp.get("result").cloned().unwrap_or(Value::Null);
        collect_chunks(
            &self.host,
            first,
            max_rows,
            |n| Ok(self.chunk(done, n)?),
            |link| {
                if !self.settings.external_links {
                    return Err(net(format!(
                        "Databricks {}: the API returned external links, which are not allowed",
                        self.host
                    ))
                    .into());
                }
                // a link without its place has no other one to ask for: no chunk is the last number
                let n = link
                    .get("chunk_index")
                    .and_then(Value::as_u64)
                    .unwrap_or(u64::MAX);
                let bytes = self.file(done, n, Some(link.clone()), &Stop::default())?;
                Ok(link_rows(&self.host, &bytes)?)
            },
        )
    }

    /// The files of a result of JSON files, when there are several and the manifest counts them.
    fn json_files(&self, done: &Done, max_rows: usize) -> Result<Option<Files>, Fail> {
        let links = done.resp.get("result").and_then(|r| link_of(r, 0));
        let counted = done.resp.pointer("/manifest/total_chunk_count").is_some();
        if links.is_none() || !counted || !self.settings.external_links {
            return Ok(None);
        }
        Ok(Some(Files::counted(&self.host, &done.resp, max_rows)?).filter(|f| f.count > 1))
    }

    /// Reads the JSON files of a result as [`Client::arrow_rows`] does the Arrow ones; how many rows.
    fn json_files_rows(
        &self,
        done: &Done,
        files: &Files,
        columns: Vec<RemoteColumn>,
        max_rows: usize,
        out: &mut Rows<'_, '_>,
    ) -> Result<usize, Fail> {
        let first = done.resp.get("result").and_then(|r| link_of(r, 0));
        let sizes = |i: usize| files.chunk(i).bytes;
        let read = |i: usize, stop: &Stop| {
            let link = if i == 0 { first.cloned() } else { None };
            let bytes = self.file(done, i as u64, link, stop)?;
            let mut rows = Vec::new();
            push_rows(&self.host, link_rows(&self.host, &bytes)?, max_rows, &mut rows)?;
            files.check(&self.host, i, rows.len())?;
            let before = usize::try_from(files.chunk(i).offset).unwrap_or(usize::MAX);
            let typed = typed_rows_after(
                before,
                Answer {
                    columns: columns.clone(),
                    rows,
                },
            )?;
            Ok(typed)
        };
        let mut total = 0usize;
        links::in_order(
            files.count,
            &sizes,
            self.settings.parallel_files,
            &read,
            &mut |_, rows| {
                total = files.add(&self.host, total, rows.rows.len(), max_rows)?;
                Ok(out.give(rows)?)
            },
        )?;
        files.all(&self.host, total)?;
        Ok(total)
    }

    /// Reads the Arrow files of a result, several at a time, and hands their rows over in order;
    /// how many.
    fn arrow_rows(
        &self,
        done: &Done,
        columns: Vec<RemoteColumn>,
        max_rows: usize,
        out: &mut Rows<'_, '_>,
    ) -> Result<usize, Fail> {
        let files = Files::of(&self.host, &done.resp, max_rows)?;
        let first = done.resp.get("result").and_then(|r| link_of(r, 0));
        let most = self.settings.parallel_files;
        let max_bytes = usize::try_from(self.settings.max_response_bytes).unwrap_or(usize::MAX);
        let bytes_of = |i: usize, stop: &Stop| {
            let link = if i == 0 { first.cloned() } else { None };
            self.file(done, i as u64, link, stop)
        };
        let sizes = |i: usize| files.chunk(i).bytes;
        let mut total = 0usize;
        let Rows { to, begun } = out;
        match to {
            To::Values(give) => {
                let read = |i: usize, stop: &Stop| {
                    let bytes = bytes_of(i, stop)?;
                    let mut kept = Kept::default();
                    let offset = files.chunk(i).offset;
                    let n = arrow::write_rows(&bytes, &columns, offset, max_rows, max_bytes, &mut kept)?;
                    files.check(&self.host, i, n)?;
                    Ok(kept.rows)
                };
                links::in_order(files.count, &sizes, most, &read, &mut |i, rows| {
                    total = files.add(&self.host, total, rows.len(), max_rows)?;
                    if rows.is_empty() && i > 0 {
                        return Ok(());
                    }
                    *begun = true;
                    Ok(give(RemoteRows {
                        columns: columns.clone(),
                        rows,
                    })?)
                })?;
                if files.count == 0 {
                    give(RemoteRows {
                        columns: columns.clone(),
                        rows: Vec::new(),
                    })?;
                }
            }
            To::Columns(cols) => {
                cols.begin(&columns)?;
                let maker = cols.maker();
                let read = |i: usize, stop: &Stop| {
                    let bytes = bytes_of(i, stop)?;
                    let chunk = files.chunk(i);
                    let mut count = 0usize;
                    let mut shape: Option<Fail> = None;
                    let room = chunk
                        .rows
                        .and_then(|r| usize::try_from(r).ok())
                        .unwrap_or(usize::MAX);
                    let made = maker.make(room, |rows| {
                        match arrow::write_rows(&bytes, &columns, chunk.offset, max_rows, max_bytes, rows) {
                            Ok(n) => {
                                count = n;
                                Ok(())
                            }
                            Err(e) => {
                                shape = Some(e.into());
                                Err(net("Databricks: a result file was not read"))
                            }
                        }
                    });
                    if let Some(f) = shape {
                        return Err(f);
                    }
                    files.check(&self.host, i, count)?;
                    Ok((count, made?))
                };
                links::in_order(files.count, &sizes, most, &read, &mut |_, (n, made)| {
                    total = files.add(&self.host, total, n, max_rows)?;
                    *begun = true;
                    Ok(cols.hand_made(made)?)
                })?;
                cols.finish(columns.clone())?;
            }
        }
        files.all(&self.host, total)?;
        Ok(total)
    }

    fn log(&self, st: &Statement, rows: usize, started: Instant) {
        let Ok(mut log) = self.log.lock() else { return };
        let params: Vec<String> = st
            .parameters
            .iter()
            .filter_map(|p| {
                Some(format!(
                    "{} = {}",
                    p.get("name")?.as_str()?,
                    serde_json::to_string(p.get("value")?).ok()?
                ))
            })
            .collect();
        let sql = if params.is_empty() {
            st.sql.clone()
        } else {
            format!("{} -- {}", st.sql, params.join(", "))
        };
        log.push(Executed {
            host: self.host.clone(),
            sql,
            rows,
            millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        });
    }
}

/// How a refusal of a [`Way`] by the workspace, not by its storage, begins.
const NOT_THIS_WAY: &str = "not given so: ";

/// Whether a failed statement's message says that its result was over what `INLINE` answers hold (a real
/// workspace's words, 2026-12-31: "Inline byte limit exceeded … disposition=EXTERNAL_LINKS").
fn over_inline(message: &str) -> bool {
    message.contains("Inline byte limit exceeded") || message.contains(TRUNCATED)
}

/// What is added to the error of a statement that may write, when its answer was lost.
const MAY_HAVE_RUN: &str =
    " (the statement may have run: BIcraft does not send again a query that may write)";

/// What [`result_columns`] says of a result cut short.
const TRUNCATED: &str = "the result was truncated (the inline result limit)";

fn is_arrow(resp: &Value) -> bool {
    resp.pointer("/manifest/format").and_then(Value::as_str) == Some("ARROW_STREAM")
}

/// The link of chunk `n` in a chunk's answer (today it holds one link).
fn link_of(chunk: &Value, n: u64) -> Option<&Value> {
    let links = chunk.get("external_links")?.as_array()?;
    let at = |l: &&Value| l.get("chunk_index").and_then(Value::as_u64) == Some(n);
    links
        .iter()
        .find(at)
        .or_else(|| links.first().filter(|l| l.get("chunk_index").is_none()))
}

/// What the manifest says of one chunk.
#[derive(Debug, Clone, Copy, Default)]
struct Chunk {
    rows: Option<u64>,
    bytes: Option<u64>,
    offset: u64,
}

/// The files of a result, as its manifest lists them.
struct Files {
    count: usize,
    rows: Option<u64>,
    chunks: HashMap<u64, Chunk>,
}

impl Files {
    fn of(host: &str, resp: &Value, max_rows: usize) -> Result<Self, Fail> {
        let manifest = resp.get("manifest").unwrap_or(&Value::Null);
        if let Some(name) = types::not_arrow(manifest) {
            return Err(Fail::Shape(format!("column `{name}` is asked for as JSON text")));
        }
        Files::counted(host, resp, max_rows)
    }

    /// [`Files::of`], whatever the format of the files.
    fn counted(host: &str, resp: &Value, max_rows: usize) -> Result<Self, Fail> {
        let manifest = resp.get("manifest").unwrap_or(&Value::Null);
        let number = |v: &Value, name: &str| v.get(name).and_then(Value::as_u64);
        let rows = number(manifest, "total_row_count");
        if rows.is_some_and(|r| r > u64::try_from(max_rows).unwrap_or(u64::MAX)) {
            return Err(Fail::Error(too_many(host, max_rows)));
        }
        let listed = manifest.get("chunks").and_then(Value::as_array);
        let chunks: HashMap<u64, Chunk> = listed
            .into_iter()
            .flatten()
            .filter_map(|c| {
                let chunk = Chunk {
                    rows: number(c, "row_count"),
                    bytes: number(c, "byte_count"),
                    offset: number(c, "row_offset").unwrap_or(0),
                };
                Some((number(c, "chunk_index")?, chunk))
            })
            .collect();
        let first = resp.get("result").and_then(|r| link_of(r, 0));
        let count = match (number(manifest, "total_chunk_count"), listed) {
            (Some(n), _) => usize::try_from(n).unwrap_or(usize::MAX),
            (None, Some(l)) => l.len(),
            (None, None) if first.is_some_and(|l| l.get("next_chunk_index").is_some()) => {
                return Err(Fail::Shape("the manifest does not count the files".into()));
            }
            (None, None) => usize::from(first.is_some()),
        };
        if count > MAX_CHUNKS {
            return Err(net(format!("Databricks {host}: too many result chunks")).into());
        }
        // an empty result may count a chunk that has no file
        let count = if rows == Some(0) && first.is_none() {
            0
        } else {
            count
        };
        Ok(Files { count, rows, chunks })
    }

    fn chunk(&self, i: usize) -> Chunk {
        self.chunks.get(&(i as u64)).copied().unwrap_or_default()
    }

    /// No row may be missing: chunk `i` has the rows the manifest says.
    fn check(&self, host: &str, i: usize, rows: usize) -> Result<(), ConnectError> {
        match self.chunk(i).rows {
            Some(said) if said != rows as u64 => Err(net(format!(
                "Databricks {host}: the file of chunk {i} has {rows} rows, not {said}"
            ))),
            _ => Ok(()),
        }
    }

    fn add(&self, host: &str, total: usize, rows: usize, max_rows: usize) -> Result<usize, ConnectError> {
        let total = total.saturating_add(rows);
        if total > max_rows {
            return Err(too_many(host, max_rows));
        }
        Ok(total)
    }

    fn all(&self, host: &str, total: usize) -> Result<(), ConnectError> {
        match self.rows {
            Some(said) if said != total as u64 => Err(net(format!(
                "Databricks {host}: {total} rows were read, not {said}"
            ))),
            _ => Ok(()),
        }
    }
}

fn too_many(host: &str, max_rows: usize) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Limit,
        format!("Databricks {host}: more than {max_rows} rows"),
    )
}

/// The rows of a result file of JSON (an array of rows).
fn link_rows(host: &str, bytes: &[u8]) -> Result<Vec<Value>, ConnectError> {
    match serde_json::from_slice(bytes) {
        Ok(Value::Array(rows)) => Ok(rows),
        _ => Err(net(format!(
            "Databricks {host}: a result file is not a JSON array of rows"
        ))),
    }
}

/// The columns of a `SUCCEEDED` statement answer; a truncated result is an error.
fn result_columns(host: &str, resp: &Value) -> Result<Vec<RemoteColumn>, ConnectError> {
    let manifest = resp.get("manifest").cloned().unwrap_or(Value::Null);
    if manifest.get("truncated").and_then(Value::as_bool) == Some(true) {
        return Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!("Databricks {host}: {TRUNCATED}; allow external links for large tables (external_links)"),
        ));
    }
    manifest_columns(&manifest)
}

/// Adds the rows of a part of a result to `rows`, at most `max_rows` in all.
fn push_rows(
    host: &str,
    part: Vec<Value>,
    max_rows: usize,
    rows: &mut Vec<Vec<Value>>,
) -> Result<(), ConnectError> {
    for r in part {
        let Value::Array(cells) = r else {
            return Err(net(format!("Databricks {host}: a result row is not an array")));
        };
        if rows.len() >= max_rows {
            return Err(too_many(host, max_rows));
        }
        rows.push(cells);
    }
    Ok(())
}

/// The rows of a result from its first chunk on: each chunk's inline `data_array` and the rows of
/// its `external_links` (each read by `external`), then the chunk `next_chunk(n)` returns while
/// one is named; at most `max_rows` rows.
fn collect_chunks(
    host: &str,
    first: Value,
    max_rows: usize,
    mut next_chunk: impl FnMut(u64) -> Result<Value, Fail>,
    mut external: impl FnMut(&Value) -> Result<Vec<Value>, Fail>,
) -> Result<Vec<Vec<Value>>, Fail> {
    let mut rows: Vec<Vec<Value>> = Vec::new();
    let mut chunk = first;
    let mut chunks = 0usize;
    loop {
        chunks = chunks.saturating_add(1);
        if chunks > MAX_CHUNKS {
            return Err(net(format!("Databricks {host}: too many result chunks")).into());
        }
        if let Some(Value::Array(data)) = chunk.get("data_array") {
            push_rows(host, data.clone(), max_rows, &mut rows)?;
        }
        if let Some(Value::Array(links)) = chunk.get("external_links") {
            for l in links {
                push_rows(host, external(l)?, max_rows, &mut rows)?;
            }
        }
        // Inline results name the next chunk on the result; external links on each link.
        let next = chunk.get("next_chunk_index").and_then(Value::as_u64).or_else(|| {
            chunk
                .get("external_links")
                .and_then(Value::as_array)
                .and_then(|l| l.last())
                .and_then(|l| l.get("next_chunk_index"))
                .and_then(Value::as_u64)
        });
        let Some(next) = next else {
            break;
        };
        chunk = next_chunk(next)?;
    }
    Ok(rows)
}

/// The rows of `a` as M values, one per column.
pub(crate) fn typed_rows(a: Answer) -> Result<RemoteRows, ConnectError> {
    typed_rows_after(0, a)
}

/// [`typed_rows`] of a part of the result that `before` rows come before.
fn typed_rows_after(before: usize, a: Answer) -> Result<RemoteRows, ConnectError> {
    bicraft_data::remote_sql::typed_rows_after("Databricks", before, a.columns, a.rows, types::value)
}

/// Reads a statement's answer from response bodies, as a query reads it but with no network:
/// `bodies[0]` is the `SUCCEEDED` statement answer; each further chunk and each external link's
/// file takes the next body, in the order the query asks for them; at most `max_rows` rows,
/// typed. For hostile-input tests (the `databricks_answers` fuzz target and the crate's smoke
/// test).
#[doc(hidden)]
pub fn read_answer(bodies: &[&[u8]], max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let next = std::cell::Cell::new(0usize);
    let body = || -> Result<&[u8], ConnectError> {
        let n = next.get();
        next.set(n.saturating_add(1));
        bodies
            .get(n)
            .copied()
            .ok_or_else(|| net(format!("Databricks: no response {n}")))
    };
    let json = |bytes: &[u8]| -> Result<Value, ConnectError> {
        serde_json::from_slice(bytes).map_err(|_| net("Databricks: a response is not JSON"))
    };
    let resp = json(body()?)?;
    let state = resp
        .pointer("/status/state")
        .and_then(Value::as_str)
        .unwrap_or("");
    if state != "SUCCEEDED" {
        return Err(net(format!(
            "Databricks: the statement is in state `{}`",
            state.chars().take(20).collect::<String>()
        )));
    }
    let columns = result_columns("test", &resp)?;
    let told = |f: Fail| match f {
        Fail::Error(e) => e,
        Fail::Refused(m) | Fail::Shape(m) => net(m),
    };
    if is_arrow(&resp) {
        let files = Files::of("test", &resp, max_rows).map_err(told)?;
        let mut kept = Kept::default();
        let mut total = 0usize;
        for i in 0..files.count {
            if i > 0 {
                link_of(&json(body()?)?, i as u64).ok_or_else(|| net("Databricks: no link"))?;
            }
            let n = arrow::write_rows(body()?, &columns, 0, max_rows, READ_MOST, &mut kept)
                .map_err(|e| told(e.into()))?;
            files.check("test", i, n)?;
            total = files.add("test", total, n, max_rows)?;
        }
        files.all("test", total)?;
        return Ok(RemoteRows {
            columns,
            rows: kept.rows,
        });
    }
    let first = resp.get("result").cloned().unwrap_or(Value::Null);
    let rows = collect_chunks(
        "test",
        first,
        max_rows,
        |_| Ok(json(body()?)?),
        |_| Ok(link_rows("test", body()?)?),
    )
    .map_err(told)?;
    typed_rows(Answer { columns, rows })
}

/// Bytes of texts a file read by [`read_answer`] may give.
const READ_MOST: usize = 16 << 20;

/// The columns of a result manifest, in position order.
fn manifest_columns(manifest: &Value) -> Result<Vec<RemoteColumn>, ConnectError> {
    let Some(Value::Array(cols)) = manifest.pointer("/schema/columns") else {
        return Ok(Vec::new());
    };
    let mut out: Vec<(u64, RemoteColumn)> = Vec::with_capacity(cols.len());
    for (i, c) in cols.iter().enumerate() {
        let name = c
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| net("Databricks: a result column has no name"))?;
        let type_name = c.get("type_name").and_then(Value::as_str).unwrap_or("STRING");
        let type_text = c.get("type_text").and_then(Value::as_str).unwrap_or("");
        let pos = c.get("position").and_then(Value::as_u64).unwrap_or(i as u64);
        out.push((pos, types::column(name, type_name, type_text)));
    }
    out.sort_by_key(|(p, _)| *p);
    Ok(out.into_iter().map(|(_, c)| c).collect())
}
