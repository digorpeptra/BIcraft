//! A scripted BigQuery REST server on 127.0.0.1 for tests (feature `fake-server`): it serves the
//! methods the connector calls as Google's BigQuery REST reference (v2) describes them, under
//! `/bigquery/v2/`: `projects.list`, `datasets.list`, `tables.list` (paged by `pageToken`),
//! `tables.get`, `jobs.query` and `jobs.getQueryResults` (paged by `maxResults` and
//! `pageToken`). It refuses a request without the script's bearer token with HTTP 401 and
//! answers each query with what the script gives: rows (after a number of polls answered
//! `jobComplete: false`), an API error, pages whose tokens never end, a job that never
//! completes, an answer sent one byte at a time, or raw bytes. With [`Sts`], it also serves the
//! token exchange of Google's Security Token Service (`POST /v1/token`): it checks the RFC 8693
//! fields, the audience and the subject token, and answers the script's token, or refuses with
//! HTTP 400. Written for these tests from the public API reference; no Google service is involved.
//!
//! Role: serve connector (test)

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

/// What the server answers to one query.
#[derive(Debug, Clone)]
pub enum Reply {
    /// The schema's fields (BigQuery's `TableFieldSchema` list) and the rows, each cell as the
    /// API writes it (text, `null`, or a nested record or array).
    Rows { fields: Value, rows: Vec<Vec<Value>> },
    /// An API error with its HTTP status, `reason` and message.
    Error {
        status: u16,
        reason: String,
        message: String,
    },
    /// A complete job whose every page is empty and names a next one.
    EndlessPages,
    /// A job that never completes.
    NeverComplete,
    /// The first response of the reply, each byte `gap` after the last.
    Drip { reply: Box<Reply>, gap: Duration },
    /// Raw bytes with a status.
    Raw { status: u16, body: String },
}

impl Reply {
    /// Columns as `(name, type)`, then the rows' cells as text (`None` for `NULL`).
    pub fn rows(columns: &[(&str, &str)], rows: &[Vec<Option<&str>>]) -> Self {
        Reply::Rows {
            fields: Value::Array(
                columns
                    .iter()
                    .map(|(n, t)| json!({"name": n, "type": t, "mode": "NULLABLE"}))
                    .collect(),
            ),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|c| c.map_or(Value::Null, |t| json!(t))).collect())
                .collect(),
        }
    }

    /// The error the API gives with `status`, `reason` (`notFound`, `invalidQuery`, …) and
    /// `message`.
    pub fn error(status: u16, reason: &str, message: &str) -> Self {
        Reply::Error {
            status,
            reason: reason.into(),
            message: message.into(),
        }
    }
}

/// Answers a query's SQL.
pub type Answer = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// A table or view of the fake.
#[derive(Debug, Clone)]
pub struct Table {
    pub project: String,
    pub dataset: String,
    pub name: String,
    /// `TABLE` or `VIEW`.
    pub kind: String,
    /// Its schema's fields.
    pub fields: Value,
}

impl Table {
    pub fn new(project: &str, dataset: &str, name: &str, columns: &[(&str, &str)]) -> Self {
        Self {
            project: project.into(),
            dataset: dataset.into(),
            name: name.into(),
            kind: "TABLE".into(),
            fields: Value::Array(
                columns
                    .iter()
                    .map(|(n, t)| json!({"name": n, "type": t, "mode": "NULLABLE"}))
                    .collect(),
            ),
        }
    }
}

/// The server's token, its catalog and its answers.
#[derive(Clone)]
pub struct Script {
    pub token: String,
    pub projects: Vec<String>,
    pub tables: Vec<Table>,
    pub answer: Answer,
    /// Polls answered `jobComplete: false` before a job completes.
    pub pending: usize,
    /// Most rows on one page, whatever `maxResults` asks.
    pub page_rows: usize,
    /// Most items on one page of a listing.
    pub list_page: usize,
    /// Listings name a next page forever.
    pub endless_listing: bool,
    /// The token exchange the fake STS (`POST /v1/token`) accepts, when it serves one.
    pub sts: Option<Sts>,
    /// Accepts these subject tokens instead of [`Sts::subject_token`].
    pub subject_check: Option<SubjectCheck>,
}

/// What the fake STS accepts: RFC 8693's fields as Google's STS takes them, the Entra token
/// `subject_token` of type JWT for `audience`; it answers the script's token.
#[derive(Debug, Clone)]
pub struct Sts {
    pub subject_token: String,
    pub audience: String,
}

/// Which Entra tokens the fake STS accepts, when not only [`Sts::subject_token`] (a sign-in's,
/// issued while the test runs).
pub type SubjectCheck = Arc<dyn Fn(&str) -> bool + Send + Sync>;

impl Script {
    pub fn new(token: &str, projects: &[&str], tables: Vec<Table>, answer: Answer) -> Self {
        Self {
            token: token.into(),
            projects: projects.iter().map(|p| p.to_string()).collect(),
            tables,
            answer,
            pending: 0,
            page_rows: 1000,
            list_page: 1000,
            endless_listing: false,
            sts: None,
            subject_check: None,
        }
    }
}

/// What the server saw.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// Each request's method and target (path and query string).
    pub requests: Vec<(String, String)>,
    /// Whether each request carried the right bearer token.
    pub signed: Vec<bool>,
    /// The SQL of each query that passed the sign-in, with the project it was run in.
    pub queries: Vec<(String, String)>,
    /// The form fields of each token exchange the STS received (decoded), with whether the
    /// request carried an `Authorization` header (it must not).
    pub exchanges: Vec<(HashMap<String, String>, bool)>,
}

impl Seen {
    /// The SQL of the queries, in order.
    pub fn sql(&self) -> Vec<String> {
        self.queries.iter().map(|(_, q)| q.clone()).collect()
    }
}

struct Job {
    reply: Reply,
    pending: usize,
}

struct State {
    seen: Seen,
    jobs: HashMap<String, Job>,
    next: u64,
}

/// A running server (it stops with the test process).
pub struct FakeServer {
    port: u16,
    state: Arc<Mutex<State>>,
}

impl FakeServer {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The API root clients use: `http://127.0.0.1:<port>/bigquery/v2/`.
    pub fn root(&self) -> String {
        format!("http://127.0.0.1:{}/bigquery/v2/", self.port)
    }

    /// The token exchange URL clients use: `http://127.0.0.1:<port>/v1/token`.
    pub fn sts_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1/token", self.port)
    }

    pub fn seen(&self) -> Seen {
        lock(&self.state).seen.clone()
    }
}

fn lock(m: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    match m.lock() {
        Ok(s) => s,
        Err(p) => p.into_inner(),
    }
}

/// Starts a server answering with `script`.
pub fn start(script: Script) -> std::io::Result<FakeServer> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let state = Arc::new(Mutex::new(State {
        seen: Seen::default(),
        jobs: HashMap::new(),
        next: 0,
    }));
    let s2 = Arc::clone(&state);
    let script = Arc::new(script);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            // no wait for the client's delayed acknowledgement between the parts of a reply
            let _ = conn.set_nodelay(true);
            let (script, state) = (Arc::clone(&script), Arc::clone(&s2));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(conn, &script, &state);
            });
        }
    });
    Ok(FakeServer { port, state })
}

/// A percent-encoded text decoded.
fn decode(t: &str) -> String {
    let b = t.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        if c == b'%'
            && let Some(h) = t.get(i + 1..i + 3)
            && let Ok(v) = u8::from_str_radix(h, 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(c);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What one request gets: a status and a body, sent whole or a byte at a time.
struct Out {
    status: u16,
    body: Vec<u8>,
    gap: Option<Duration>,
}

fn ok(v: Value) -> Out {
    Out {
        status: 200,
        body: v.to_string().into_bytes(),
        gap: None,
    }
}

fn error(status: u16, reason: &str, message: &str) -> Out {
    Out {
        status,
        body: json!({"error": {"code": status, "message": message, "errors": [{"reason": reason, "message": message}]}})
            .to_string()
            .into_bytes(),
        gap: None,
    }
}

/// Serves the requests of one connection.
fn serve(conn: TcpStream, script: &Script, state: &Mutex<State>) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut out = conn.try_clone()?;
    let mut r = BufReader::new(conn);
    loop {
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut words = line.split_whitespace();
        let method = words.next().unwrap_or("").to_string();
        let target = words.next().unwrap_or("").to_string();
        let mut headers: Vec<(String, String)> = Vec::new();
        loop {
            let mut l = String::new();
            if r.read_line(&mut l)? == 0 || l.trim().is_empty() || headers.len() > 100 {
                break;
            }
            if let Some((n, v)) = l.split_once(':') {
                headers.push((n.trim().to_ascii_lowercase(), v.trim().to_string()));
            }
        }
        let header = |n: &str| {
            headers
                .iter()
                .find(|(k, _)| k == n)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        let len = header("content-length")
            .parse::<usize>()
            .unwrap_or(0)
            .min(16 << 20);
        let mut body = vec![0; len];
        r.read_exact(&mut body)?;
        if method == "POST" && target == "/v1/token" {
            let reply = exchange(&body, !header("authorization").is_empty(), script, state);
            if !send(&mut out, &reply)? {
                return Ok(());
            }
            continue;
        }
        let signed = header("authorization") == format!("Bearer {}", script.token);
        {
            let mut s = lock(state);
            s.seen.requests.push((method.clone(), target.clone()));
            s.seen.signed.push(signed);
        }
        let reply = if signed {
            route(&method, &target, &body, script, state)
        } else {
            error(
                401,
                "authError",
                "Request had invalid authentication credentials. Expected OAuth 2 access token.",
            )
        };
        if !send(&mut out, &reply)? {
            return Ok(());
        }
    }
}

/// The fake STS's answer to a token exchange: the script's token when every field is as Google's
/// STS wants it, else HTTP 400 with RFC 6749's `error` and `error_description`.
fn exchange(body: &[u8], authorization: bool, script: &Script, state: &Mutex<State>) -> Out {
    let fields: HashMap<String, String> = String::from_utf8_lossy(body)
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (decode(k), decode(&v.replace('+', " "))))
        .collect();
    lock(state).seen.exchanges.push((fields.clone(), authorization));
    let refuse = |error: &str, about: &str| Out {
        status: 400,
        body: json!({"error": error, "error_description": about})
            .to_string()
            .into_bytes(),
        gap: None,
    };
    let Some(sts) = &script.sts else {
        return error(404, "notFound", "the fake serves no token exchange");
    };
    let field = |k: &str| fields.get(k).map(String::as_str).unwrap_or("");
    let user_project = serde_json::from_str::<Value>(field("options"))
        .ok()
        .and_then(|o| o.get("userProject").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    if authorization {
        refuse(
            "invalid_request",
            "the token exchange takes no Authorization header",
        )
    } else if field("grant_type") != crate::sts::GRANT_TYPE {
        refuse("unsupported_grant_type", "grant_type must be token-exchange")
    } else if field("requested_token_type") != crate::sts::REQUESTED_TOKEN_TYPE {
        refuse("invalid_request", "requested_token_type must be an access token")
    } else if field("subject_token_type") != crate::sts::SUBJECT_TOKEN_TYPE {
        refuse("invalid_request", "Invalid subject_token_type")
    } else if field("scope") != crate::sts::SCOPE {
        refuse("invalid_scope", "scope must be cloud-platform")
    } else if field("audience") != sts.audience {
        refuse(
            "invalid_target",
            "The audience in the request does not match a workforce pool provider",
        )
    } else if !script
        .subject_check
        .as_ref()
        .map_or(field("subject_token") == sts.subject_token, |c| {
            c(field("subject_token"))
        })
    {
        // a hostile answer: the refused token echoed back (the client must hide it)
        refuse(
            "invalid_grant",
            &format!(
                "The subject token {} could not be verified",
                field("subject_token")
            ),
        )
    } else if user_project.is_empty() {
        refuse("invalid_request", "options must name a userProject")
    } else {
        ok(json!({
            "access_token": script.token,
            "issued_token_type": crate::sts::REQUESTED_TOKEN_TYPE,
            "token_type": "Bearer",
            "expires_in": 3600,
        }))
    }
}

/// The answer to one signed request.
fn route(method: &str, target: &str, body: &[u8], script: &Script, state: &Mutex<State>) -> Out {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let path = path.strip_prefix("/bigquery/v2/").unwrap_or(path);
    let params: HashMap<String, String> = query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), decode(v)))
        .collect();
    let offset = |p: &str| {
        params
            .get("pageToken")
            .and_then(|t| t.strip_prefix(p))
            .and_then(|t| t.parse::<usize>().ok())
            .unwrap_or(0)
    };
    let segs: Vec<String> = path.split('/').map(decode).collect();
    let segs: Vec<&str> = segs.iter().map(String::as_str).collect();
    let listing = |key: &str, items: Vec<Value>| {
        let from = offset("l");
        let to = from.saturating_add(script.list_page).min(items.len());
        let page: Vec<Value> = items.get(from..to).unwrap_or_default().to_vec();
        let mut v = json!({ key: page });
        if to < items.len() || script.endless_listing {
            v["nextPageToken"] = json!(format!("l{}", from + script.list_page.max(1)));
        }
        ok(v)
    };
    match (method, segs.as_slice()) {
        ("GET", ["projects"]) => listing(
            "projects",
            script
                .projects
                .iter()
                .map(|p| json!({"id": p, "projectReference": {"projectId": p}, "friendlyName": p}))
                .collect(),
        ),
        ("GET", ["projects", p, "datasets"]) => {
            let mut ds: Vec<&str> = script
                .tables
                .iter()
                .filter(|t| t.project == *p)
                .map(|t| t.dataset.as_str())
                .collect();
            ds.dedup();
            listing(
                "datasets",
                ds.iter()
                    .map(|d| json!({"datasetReference": {"projectId": p, "datasetId": d}}))
                    .collect(),
            )
        }
        ("GET", ["projects", p, "datasets", d, "tables"]) => listing(
            "tables",
            script
                .tables
                .iter()
                .filter(|t| t.project == *p && t.dataset == *d)
                .map(|t| {
                    json!({"tableReference": {"projectId": p, "datasetId": d, "tableId": t.name}, "type": t.kind})
                })
                .collect(),
        ),
        ("GET", ["projects", p, "datasets", d, "tables", n]) => {
            match script
                .tables
                .iter()
                .find(|t| t.project == *p && t.dataset == *d && t.name == *n)
            {
                Some(t) => ok(json!({
                    "tableReference": {"projectId": p, "datasetId": d, "tableId": n},
                    "type": t.kind,
                    "schema": {"fields": t.fields},
                })),
                None => error(404, "notFound", &format!("Not found: Table {p}:{d}.{n}")),
            }
        }
        ("POST", ["projects", p, "queries"]) => {
            let req: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
            let sql = req.get("query").and_then(Value::as_str).unwrap_or("").to_string();
            if req.get("useLegacySql") != Some(&Value::Bool(false)) {
                return error(400, "invalidQuery", "the fake runs GoogleSQL only (useLegacySql: false)");
            }
            let max = req
                .get("maxResults")
                .and_then(Value::as_u64)
                .map_or(usize::MAX, |m| usize::try_from(m).unwrap_or(usize::MAX));
            let reply = (script.answer)(&sql);
            let id = {
                let mut s = lock(state);
                s.seen.queries.push((p.to_string(), sql));
                s.next += 1;
                let id = format!("job_{}", s.next);
                s.jobs.insert(
                    id.clone(),
                    Job {
                        reply,
                        pending: script.pending,
                    },
                );
                id
            };
            job_page(p, &id, 0, max, script, state)
        }
        ("GET", ["projects", p, "queries", id]) => {
            let max = params
                .get("maxResults")
                .and_then(|m| m.parse::<usize>().ok())
                .unwrap_or(usize::MAX);
            job_page(p, id, offset("o"), max, script, state)
        }
        _ => error(404, "notFound", &format!("the fake has no {method} {path}")),
    }
}

/// A page of job `id` from row `from`, at most `max` rows.
fn job_page(project: &str, id: &str, from: usize, max: usize, script: &Script, state: &Mutex<State>) -> Out {
    let (reply, waiting) = {
        let mut s = lock(state);
        let Some(job) = s.jobs.get_mut(id) else {
            return error(404, "notFound", &format!("Not found: Job {project}:{id}"));
        };
        let waiting = job.pending > 0;
        job.pending = job.pending.saturating_sub(1);
        (job.reply.clone(), waiting)
    };
    let reference = json!({"projectId": project, "jobId": id, "location": "US"});
    let pending = || ok(json!({"jobComplete": false, "jobReference": reference}));
    let rows_page = |fields: &Value, rows: &[Vec<Value>]| {
        let to = from.saturating_add(max.min(script.page_rows)).min(rows.len());
        let page: Vec<Value> = rows
            .get(from..to)
            .unwrap_or_default()
            .iter()
            .map(|r| json!({"f": r.iter().map(|c| json!({"v": c})).collect::<Vec<_>>()}))
            .collect();
        let mut v = json!({
            "kind": "bigquery#queryResponse",
            "jobComplete": true,
            "jobReference": reference,
            "schema": {"fields": fields},
            "totalRows": rows.len().to_string(),
            "rows": page,
        });
        if to < rows.len() {
            v["pageToken"] = json!(format!("o{to}"));
        }
        ok(v)
    };
    let mut reply = reply;
    let mut gap = None;
    if let Reply::Drip { reply: inner, gap: g } = reply {
        reply = *inner;
        gap = Some(g);
    }
    let mut out = match &reply {
        _ if waiting => pending(),
        Reply::NeverComplete => pending(),
        Reply::Rows { fields, rows } => rows_page(fields, rows),
        Reply::Error {
            status,
            reason,
            message,
        } => error(*status, reason, message),
        Reply::EndlessPages => ok(json!({
            "jobComplete": true,
            "jobReference": reference,
            "schema": {"fields": [{"name": "x", "type": "INT64"}]},
            "rows": [],
            "pageToken": format!("o{}", from + 1),
        })),
        Reply::Raw { status, body } => Out {
            status: *status,
            body: body.clone().into_bytes(),
            gap: None,
        },
        Reply::Drip { .. } => error(500, "backendError", "a drip inside a drip"),
    };
    out.gap = gap;
    out
}

/// Writes `reply`; false when the connection is to be closed after it.
fn send(out: &mut TcpStream, reply: &Out) -> std::io::Result<bool> {
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json; charset=UTF-8\r\nContent-Length: {}\r\n\r\n",
        reply.status,
        if reply.status == 200 { "OK" } else { "Error" },
        reply.body.len()
    );
    out.write_all(head.as_bytes())?;
    match reply.gap {
        None => out.write_all(&reply.body)?,
        Some(gap) => {
            for b in &reply.body {
                std::thread::sleep(gap);
                if out.write_all(std::slice::from_ref(b)).is_err() {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}
