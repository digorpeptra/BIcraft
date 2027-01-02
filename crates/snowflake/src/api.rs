//! Snowflake's SQL API v2 (REST, `/api/v2/statements`), as Snowflake documents it publicly
//! ("Snowflake SQL API", *Submitting a request to execute SQL statements*, *Checking the status
//! of the execution and retrieving the results*, *SQL API reference*).
//!
//! One statement: `POST /api/v2/statements` with the SQL, its `bindings`, the `warehouse`, the
//! optional `role` and a `timeout`, authenticated with a programmatic access token (`Authorization:
//! Bearer …`, `X-Snowflake-Authorization-Token-Type: PROGRAMMATIC_ACCESS_TOKEN`) or with a token made with the
//! user's private key (`KEYPAIR_JWT`). HTTP 200 carries
//! the result's metadata and its first partition; HTTP 202 means the statement still runs: `GET
//! /api/v2/statements/{handle}` with a growing interval until 200 (then `POST …/cancel` when the
//! overall wait is exceeded). HTTP 422 is a SQL error (`code`, `sqlState`, `message`). Further
//! partitions come from `GET /api/v2/statements/{handle}?partition=n`, possibly gzip-compressed.
//!
//! Requests go to the account host the query names and nowhere else: no proxy, no redirect. The
//! token is read once, only when the first request is made, and appears in no message, log or
//! error.

use std::io::Read as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteRows, RemoteType};
use bicraft_env::deadline::{self, TellStopped};
use serde_json::{Value, json};

use crate::sql::Statement;
use crate::{Settings, Token, TokenCell, types};

/// Most result partitions read for one statement.
const MAX_PARTITIONS: usize = 100_000;

fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message)
}

/// The rows of one statement, as the API returns them (values still JSON).
pub(crate) struct Answer {
    pub columns: Vec<RemoteColumn>,
    /// The decimals among them of whole numbers, `NUMBER(38, 0)`.
    pub scales: Vec<(String, i64)>,
    pub rows: Vec<Vec<Value>>,
}

/// One executed statement, for the caller's report (SQL text and bind values, never a
/// credential).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Executed {
    pub host: String,
    pub sql: String,
    pub rows: usize,
    pub millis: u64,
}

/// A parsed result (HTTP 200 of a statement): its columns, the rows of partition 0, the row
/// count the metadata announces, the number of partitions and the statement handle.
#[derive(Debug)]
pub(crate) struct Page {
    pub columns: Vec<RemoteColumn>,
    pub scales: Vec<(String, i64)>,
    pub rows: Vec<Vec<Value>>,
    pub num_rows: Option<u64>,
    pub partitions: usize,
    pub handle: Option<String>,
}

/// A statement handle, checked before it goes into a URL path.
pub(crate) fn handle_of(v: &Value) -> Result<String, String> {
    let h = v
        .get("statementHandle")
        .and_then(Value::as_str)
        .ok_or("the API returned no statementHandle")?;
    if h.is_empty()
        || h.len() > 128
        || !h
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("the API returned an unexpected statementHandle".into());
    }
    Ok(h.to_string())
}

/// The rows of a `data` array.
fn rows_of(v: &Value) -> Result<Vec<Vec<Value>>, String> {
    match v.get("data") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(rows)) => rows
            .iter()
            .map(|r| match r {
                Value::Array(cells) => Ok(cells.clone()),
                _ => Err("a result row is not an array".to_string()),
            })
            .collect(),
        Some(_) => Err("the result's data is not an array".into()),
    }
}

/// An HTTP 200 answer to a statement.
pub(crate) fn parse_result(v: &Value) -> Result<Page, String> {
    let meta = v
        .get("resultSetMetaData")
        .ok_or("the result has no resultSetMetaData")?;
    if let Some(f) = meta.get("format").and_then(Value::as_str)
        && !f.eq_ignore_ascii_case("jsonv2")
    {
        return Err(format!(
            "unsupported result format `{}`",
            f.chars().take(20).collect::<String>()
        ));
    }
    let row_type = match meta.get("rowType") {
        Some(Value::Array(a)) => a.as_slice(),
        None | Some(Value::Null) => &[],
        Some(_) => return Err("rowType is not an array".into()),
    };
    let mut columns = Vec::with_capacity(row_type.len());
    let mut scales = Vec::new();
    for c in row_type {
        let name = c
            .get("name")
            .and_then(Value::as_str)
            .ok_or("a result column has no name")?;
        let ty = c.get("type").and_then(Value::as_str).unwrap_or("text");
        let scale = c.get("scale").and_then(Value::as_i64);
        let column = types::column(
            name,
            ty,
            c.get("precision").and_then(Value::as_i64),
            scale,
            c.get("collation").and_then(Value::as_str),
        );
        if column.ty == RemoteType::Decimal {
            scales.push((column.name.clone(), scale.unwrap_or(0)));
        }
        columns.push(column);
    }
    let partitions = match meta.get("partitionInfo") {
        Some(Value::Array(p)) => p.len().max(1),
        _ => 1,
    };
    if partitions > MAX_PARTITIONS {
        return Err(format!("too many result partitions ({partitions})"));
    }
    Ok(Page {
        columns,
        scales,
        rows: rows_of(v)?,
        num_rows: meta.get("numRows").and_then(Value::as_u64),
        partitions,
        handle: handle_of(v).ok(),
    })
}

/// The answer to `GET …?partition=n`.
pub(crate) fn parse_partition(v: &Value) -> Result<Vec<Vec<Value>>, String> {
    if !v.is_object() {
        return Err("a result partition is not a JSON object".into());
    }
    rows_of(v)
}

/// The JSON of a response body, gunzipped when it is compressed; at most `max` bytes.
pub(crate) fn decode_body(bytes: &[u8], gzip: bool, max: u64) -> Result<Option<Value>, String> {
    if gzip || bytes.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(bytes)
            .take(max.saturating_add(1))
            .read_to_end(&mut out)
            .map_err(|e| format!("a compressed response cannot be read: {e}"))?;
        if out.len() as u64 > max {
            return Err(format!("a response is larger than {max} bytes"));
        }
        return Ok(serde_json::from_slice(&out).ok());
    }
    Ok(serde_json::from_slice(bytes).ok())
}

/// The rows of a finished statement: its HTTP 200 answer `first`, then partitions 1.. from
/// `partition(handle, n)`; at most `max_rows` rows.
fn collect_rows(
    host: &str,
    first: &Value,
    max_rows: usize,
    mut partition: impl FnMut(&str, usize) -> Result<Value, ConnectError>,
) -> Result<Answer, ConnectError> {
    let page = parse_result(first).map_err(|e| net(format!("Snowflake {host}: {e}")))?;
    let limit = || {
        ConnectError::new(
            ConnectErrorKind::Limit,
            format!("Snowflake {host}: more than {max_rows} rows"),
        )
    };
    if page
        .num_rows
        .is_some_and(|n| usize::try_from(n).map_or(true, |n| n > max_rows))
    {
        return Err(limit());
    }
    let mut rows = page.rows;
    if rows.len() > max_rows {
        return Err(limit());
    }
    if page.partitions > 1 {
        let handle = page
            .handle
            .ok_or_else(|| net(format!("Snowflake {host}: the API returned no statementHandle")))?;
        for n in 1..page.partitions {
            let body = partition(&handle, n)?;
            let more = parse_partition(&body).map_err(|e| net(format!("Snowflake {host}: {e}")))?;
            if more.len() > max_rows.saturating_sub(rows.len()) {
                return Err(limit());
            }
            rows.extend(more);
        }
    }
    Ok(Answer {
        columns: page.columns,
        scales: page.scales,
        rows,
    })
}

/// The rows of `a` as M values, one per column.
pub(crate) fn typed_rows(a: Answer) -> Result<RemoteRows, ConnectError> {
    bicraft_data::remote_sql::typed_rows("Snowflake", a.columns, a.rows, types::value)
}

/// Reads a statement's answer from response bodies, as a query reads it but with no network:
/// `bodies[0]` is the HTTP 200 answer, `bodies[n]` the body of partition `n` (each gunzipped
/// when it starts with the gzip magic, at most `max_bytes`); at most `max_rows` rows, typed.
/// For hostile-input tests (the `snowflake_answers` fuzz target and the crate's smoke test).
#[doc(hidden)]
pub fn read_answer(bodies: &[&[u8]], max_bytes: u64, max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let json = |n: usize| -> Result<Value, ConnectError> {
        let bytes = bodies
            .get(n)
            .ok_or_else(|| net(format!("Snowflake: no response {n}")))?;
        decode_body(bytes, false, max_bytes)
            .map_err(|e| net(format!("Snowflake: {e}")))?
            .ok_or_else(|| net(format!("Snowflake: response {n} is not JSON")))
    };
    let first = json(0)?;
    let answer = collect_rows("test", &first, max_rows, |_, n| json(n))?;
    typed_rows(answer)
}

pub(crate) struct Client {
    pub host: String,
    base: String,
    warehouse: String,
    role: Option<String>,
    agent: ureq::Agent,
    token: TokenCell,
    settings: Settings,
    log: Arc<Mutex<Vec<Executed>>>,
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

/// What `call` returns: the status (200, 202 or 422) and the JSON body.
struct Reply {
    status: u16,
    body: Value,
}

/// The id of a request, a UUID, by which Snowflake knows it when it is sent again (Snowflake SQL API, *Resubmitting a
/// request*).
fn request_id() -> Result<String, ConnectError> {
    use aws_lc_rs::rand::SecureRandom;
    let mut b = [0u8; 16];
    aws_lc_rs::rand::SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| net("Snowflake: no random bytes for the id of a request"))?;
    // (version 4, RFC 9562)
    let bits = (u128::from_be_bytes(b) & !(0xF000_u128 << 64) & !(0xC000_u128 << 48))
        | (0x4000_u128 << 64)
        | (0x8000_u128 << 48);
    let t = format!("{bits:032x}");
    let part = |r: std::ops::Range<usize>| t.get(r).unwrap_or_default();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        part(0..8),
        part(8..12),
        part(12..16),
        part(16..20),
        part(20..32)
    ))
}

impl Client {
    pub(crate) fn new(
        host: String,
        base: String,
        (warehouse, role): (String, Option<String>),
        loopback_http: bool,
        token: TokenCell,
        settings: Settings,
        log: Arc<Mutex<Vec<Executed>>>,
    ) -> Self {
        Self {
            agent: agent(!loopback_http, &settings),
            host,
            base,
            warehouse,
            role,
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
        bicraft_data::remote_sql::redact(text, token.and_then(|t| t.hidden()).as_deref())
    }

    /// One API call with retries (HTTP 429/5xx, transport errors). HTTP 200, 202 and 422 are
    /// answers; any other status is an error.
    fn call(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Reply, ConnectError> {
        self.call_while(method, path, body, &|| true)
    }

    /// [`Client::call`], which is not tried again once `wanted` says no.
    fn call_while(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Reply, ConnectError> {
        let first = format!("{}{path}", self.base);
        let token = self.token()?;
        let (said, kind) = token
            .says(&self.host)
            .map_err(|why| ConnectError::new(ConnectErrorKind::Credentials, why))?;
        let bearer = format!("Bearer {said}");
        let mut delay = self.settings.retry_delay;
        let mut attempt = 0u32;
        loop {
            attempt = attempt.saturating_add(1);
            if attempt > 1 && !wanted() {
                return Err(self.ended(&deadline::CANCELLED));
            }
            let last = attempt > self.settings.retries;
            // (a statement sent again under its own id is not run twice)
            let again = attempt > 1 && path.contains("requestId=");
            let url = format!("{first}{}", if again { "&retry=true" } else { "" });
            let sent = match (&method, body) {
                (Method::Post, b) => self
                    .agent
                    .post(&url)
                    .header("Authorization", &bearer)
                    .header("X-Snowflake-Authorization-Token-Type", kind)
                    .header("Content-Type", "application/json")
                    .header("Accept", "application/json")
                    .send(b.map(Value::to_string).unwrap_or_default()),
                (Method::Get, _) => self
                    .agent
                    .get(&url)
                    .header("Authorization", &bearer)
                    .header("X-Snowflake-Authorization-Token-Type", kind)
                    .header("Accept", "application/json")
                    .call(),
            };
            let resp = match sent {
                Ok(r) => r,
                Err(_) if !last => {
                    deadline::sleep(delay);
                    delay = delay.saturating_mul(2);
                    continue;
                }
                Err(e) => {
                    return Err(net(self.redact(format!(
                        "Snowflake {}: request to {url} failed: {e}",
                        self.host
                    ))));
                }
            };
            let status = resp.status().as_u16();
            let header = |name: &str| {
                resp.headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_ascii_lowercase)
            };
            let retry_after = header("retry-after").and_then(|v| v.trim().parse::<u64>().ok());
            let gzip = header("content-encoding").is_some_and(|v| v.contains("gzip"));
            let bytes = resp
                .into_body()
                .into_with_config()
                .limit(self.settings.max_response_bytes)
                .read_to_vec()
                .map_err(|e| {
                    net(self.redact(format!(
                        "Snowflake {}: reading the response of {url} failed: {e}",
                        self.host
                    )))
                })?;
            let parsed = decode_body(&bytes, gzip, self.settings.max_response_bytes)
                .map_err(|e| net(format!("Snowflake {}: {e}", self.host)))?;
            let api_message = || {
                let p = parsed.as_ref();
                let code = p
                    .and_then(|v| v.get("code"))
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
            match status {
                200 | 202 | 422 => {
                    let body = parsed
                        .ok_or_else(|| net(format!("Snowflake {}: {path} did not return JSON", self.host)))?;
                    return Ok(Reply { status, body });
                }
                401 => {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Credentials,
                        format!(
                            "Snowflake {} refused the credentials (HTTP 401{}); check the programmatic \
                             access token or the key pair entered for this host (source.credentials), else in {}, {} \
                             or {}",
                            self.host,
                            api_message(),
                            crate::TOKEN_ENV,
                            crate::TOKEN_FILE_ENV,
                            crate::KEY_FILE_ENV
                        ),
                    ));
                }
                403 => {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Credentials,
                        format!(
                            "Snowflake {}: permission denied (HTTP 403{})",
                            self.host,
                            api_message()
                        ),
                    ));
                }
                429 | 500 | 502 | 503 | 504 if !last => {
                    let wait = retry_after
                        .map(|s| Duration::from_secs(s.min(60)))
                        .unwrap_or(delay)
                        .max(self.settings.retry_delay);
                    deadline::sleep(wait);
                    delay = delay.saturating_mul(2);
                }
                _ => {
                    return Err(net(format!(
                        "Snowflake {}: HTTP {status} from {path}{}",
                        self.host,
                        api_message()
                    )));
                }
            }
        }
    }

    /// The error of an HTTP 422 answer: a SQL error, catchable in M.
    fn sql_error(&self, body: &Value) -> ConnectError {
        let field = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("");
        let (code, msg) = (field("code"), field("message"));
        ConnectError::new(
            ConnectErrorKind::DataSource,
            self.redact(format!(
                "Snowflake: {code}{}{msg}",
                if code.is_empty() { "" } else { ": " }
            )),
        )
    }

    fn ended(&self, why: &dyn std::fmt::Display) -> ConnectError {
        net(format!("Snowflake {}: {why}", self.host))
    }

    /// Asks for a statement to be run; its first answer, which gives its handle. That may take as long as the server
    /// waits for the statement's end (45 s): when the command ends meanwhile nobody waits here any more, and the
    /// statement is cancelled as soon as its handle comes.
    fn submit(self: &Arc<Self>, body: Value) -> Result<Reply, ConnectError> {
        let (client, late) = (Arc::clone(self), Arc::clone(self));
        let path = format!("/api/v2/statements?requestId={}", request_id()?);
        deadline::asked(
            "bicraft-submit",
            move |wanted| client.call_while(Method::Post, &path, Some(&body), wanted),
            move |first| {
                if let Ok(reply) = first
                    && reply.status == 202
                    && let Ok(handle) = handle_of(&reply.body)
                {
                    late.cancel(&handle);
                }
            },
        )
        .map_err(|e| self.ended(&e))?
    }

    fn cancel(&self, handle: &str) {
        let _ = self.call(Method::Post, &format!("/api/v2/statements/{handle}/cancel"), None);
    }

    /// Runs `st`; at most `max_rows` rows.
    pub(crate) fn run(self: &Arc<Self>, st: &Statement, max_rows: usize) -> Result<Answer, ConnectError> {
        let started = Instant::now();
        let mut body = json!({
            "statement": st.sql,
            "timeout": self.settings.max_wait.as_secs().max(1),
            "warehouse": self.warehouse,
            "parameters": {"multi_statement_count": "1", "binary_output_format": "HEX"},
        });
        if let Some(r) = &self.role {
            body["role"] = json!(r);
        }
        if let Some(d) = &st.database {
            body["database"] = json!(d);
        }
        if let Some(s) = &st.schema {
            body["schema"] = json!(s);
        }
        if !st.bindings.is_empty() {
            body["bindings"] = st.bindings_json();
        }
        let mut reply = self.submit(body)?;
        let until = started + self.settings.max_wait;
        let mut poll = self.settings.poll_initial;
        // (its warehouse does not go on for nobody)
        let running = handle_of(&reply.body).ok().filter(|_| reply.status != 200);
        let _stopped = TellStopped::new(|| {
            if let Some(handle) = &running {
                self.cancel(handle);
            }
        });
        loop {
            match reply.status {
                200 => break,
                422 => return Err(self.sql_error(&reply.body)),
                _ => {
                    let handle =
                        handle_of(&reply.body).map_err(|e| net(format!("Snowflake {}: {e}", self.host)))?;
                    if Instant::now() >= until {
                        self.cancel(&handle);
                        return Err(net(format!(
                            "Snowflake {}: the statement did not finish within {} s (cancelled)",
                            self.host,
                            self.settings.max_wait.as_secs()
                        )));
                    }
                    deadline::sleep(poll);
                    poll = poll.saturating_mul(2).min(self.settings.poll_max);
                    reply = self.call(Method::Get, &format!("/api/v2/statements/{handle}"), None)?;
                }
            }
        }
        let answer = collect_rows(&self.host, &reply.body, max_rows, |handle, n| {
            // the statement's deadline bounds the reading of its partitions too
            if Instant::now() >= until {
                return Err(net(format!(
                    "Snowflake {}: the result was not read within {} s",
                    self.host,
                    self.settings.max_wait.as_secs()
                )));
            }
            let r = self.call(
                Method::Get,
                &format!("/api/v2/statements/{handle}?partition={n}"),
                None,
            )?;
            if r.status != 200 {
                return Err(net(format!(
                    "Snowflake {}: partition {n} answered HTTP {}",
                    self.host, r.status
                )));
            }
            Ok(r.body)
        })?;
        let rows = answer.rows;
        if let Ok(mut log) = self.log.lock() {
            let binds: Vec<String> = st
                .bindings
                .iter()
                .enumerate()
                .map(|(i, (_, v))| format!("?{} = {}", i + 1, Value::String(v.clone())))
                .collect();
            let sql = if binds.is_empty() {
                st.sql.clone()
            } else {
                format!("{} -- {}", st.sql, binds.join(", "))
            };
            log.push(Executed {
                host: self.host.clone(),
                sql,
                rows: rows.len(),
                millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            });
        }
        Ok(Answer {
            columns: answer.columns,
            scales: answer.scales,
            rows,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Value {
        json!({
            "code": "090001",
            "statementHandle": "01b2-c3d4_e5",
            "resultSetMetaData": {
                "numRows": 2,
                "format": "jsonv2",
                "partitionInfo": [{"rowCount": 1}, {"rowCount": 1}],
                "rowType": [
                    {"name": "N", "type": "fixed", "precision": 38, "scale": 0},
                    {"name": "T", "type": "text", "collation": null},
                ]
            },
            "data": [["1", "a"]]
        })
    }

    #[test]
    fn results_and_partitions_parse() {
        let p = parse_result(&sample()).unwrap();
        assert_eq!(p.partitions, 2);
        assert_eq!(p.num_rows, Some(2));
        assert_eq!(p.handle.as_deref(), Some("01b2-c3d4_e5"));
        assert_eq!(
            p.columns.iter().map(|c| c.ty).collect::<Vec<_>>(),
            [RemoteType::Decimal, RemoteType::Text]
        );
        assert_eq!(p.rows, [vec![json!("1"), json!("a")]]);
        let mut bad = sample();
        bad["statementHandle"] = json!("../x");
        assert!(parse_result(&bad).unwrap().handle.is_none());
        bad["resultSetMetaData"]["format"] = json!("arrowv1");
        assert!(parse_result(&bad).is_err());
        assert_eq!(
            parse_partition(&json!({"data": [["2", null]]})).unwrap(),
            [vec![json!("2"), Value::Null]]
        );
        assert!(parse_partition(&json!([])).is_err());
        assert!(parse_partition(&json!({"data": [1]})).is_err());
    }

    #[test]
    fn gzip_bodies_are_decoded_within_the_cap() {
        use std::io::Write as _;
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(br#"{"data": [["1"]]}"#).unwrap();
        let gz = enc.finish().unwrap();
        assert_eq!(
            decode_body(&gz, false, 1 << 20).unwrap(),
            Some(json!({"data": [["1"]]}))
        );
        assert!(decode_body(&gz, true, 4).is_err());
        assert!(decode_body(&[0x1f, 0x8b, 0, 1, 2], true, 1 << 20).is_err());
        assert_eq!(decode_body(b"not json", false, 10).unwrap(), None);
    }

    /// Hostile responses: random bytes, truncations and byte flips of valid answers never panic
    /// the parsers (the crate's fuzz smoke test; values go through the type parsers too).
    #[test]
    fn hostile_responses_never_panic() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let valid = sample().to_string().into_bytes();
        let partition = br#"{"data": [["1", "2026-01-01", "x"], [null, "1.5", "-0.0"]]}"#.to_vec();
        let types = [
            RemoteType::Int64,
            RemoteType::Decimal,
            RemoteType::Double,
            RemoteType::Date,
            RemoteType::Time,
            RemoteType::DateTime,
            RemoteType::DateTimeZone,
            RemoteType::Binary,
            RemoteType::Logical,
            RemoteType::Text,
        ];
        for i in 0..4000 {
            let base = if i % 2 == 0 { &valid } else { &partition };
            let mut b = base.clone();
            match next() % 4 {
                0 => b.truncate((next() as usize) % (b.len() + 1)),
                1 => {
                    for _ in 0..1 + next() % 8 {
                        let at = (next() as usize) % b.len();
                        b[at] = next() as u8;
                    }
                }
                2 => b = (0..next() % 64).map(|_| next() as u8).collect(),
                _ => {
                    let at = (next() as usize) % b.len();
                    b.splice(at..at, [0x1f, 0x8b]);
                }
            }
            if let Ok(Some(v)) = decode_body(&b, i % 7 == 0, 1 << 16) {
                let _ = parse_partition(&v);
                if let Ok(p) = parse_result(&v) {
                    for r in &p.rows {
                        for (cell, c) in r.iter().zip(&p.columns) {
                            let _ = types::value(cell, c.ty);
                        }
                    }
                }
                for r in parse_partition(&v).unwrap_or_default() {
                    for (cell, ty) in r.iter().zip(types.iter().cycle().skip(i % types.len())) {
                        let _ = types::value(cell, *ty);
                    }
                }
            }
        }
        // Random text through every type parser.
        for _ in 0..4000 {
            let s: String = (0..next() % 24)
                .map(|_| b"0123456789.-+ eE:aZf"[(next() % 20) as usize] as char)
                .collect();
            for ty in types {
                let _ = types::value(&Value::String(s.clone()), ty);
            }
        }
    }
}
