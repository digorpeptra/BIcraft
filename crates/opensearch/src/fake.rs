//! A scripted OpenSearch SQL endpoint on 127.0.0.1 for tests (feature `fake-server`): it reads
//! each `POST /_plugins/_sql?format=jdbc` as the SQL plugin does (a JSON body with `query` and
//! `fetch_size`, or a `cursor`), answers `SHOW TABLES LIKE %`, `DESCRIBE TABLES LIKE '…'` (a
//! `LIKE` pattern: `%` and `_` match) and the `SELECT` of listed columns BIcraft writes (with
//! `IS NULL` / `IS NOT NULL` tests joined by `AND`) from its scripted indexes, pages them with
//! cursors, and records `POST /_plugins/_sql/close`. It checks every request's sign-in: none,
//! basic authentication, or an AWS Signature Version 4 it recomputes from what it received (the
//! signed headers, the body's SHA-256), refusing a wrong one as the service does. Written for
//! these tests from OpenSearch's and AWS's public documentation; no real cluster is involved.
//!
//! In the Elasticsearch dialect ([`Script::elasticsearch`]) it reads `POST /_sql?format=json`
//! instead, answers `SHOW TABLES` (`catalog`, `name`, `type`, `kind`), `SHOW COLUMNS FROM "…"`
//! (`column`, `type`, `mapping`) and the double-quoted `SELECT`, in the JSON format's `columns`
//! and `rows`, records `POST /_sql/close`, and refuses with Elasticsearch's error shape (written
//! from Elastic's public SQL documentation). A `SELECT` of a field holding an array is refused, as
//! the SQL API refuses one by default. It also serves the search API as Elastic's public
//! documentation describes it: `POST /<index>/_pit?keep_alive=…` opens a point in time, `POST
//! /_search` with `pit`, `size`, `sort` on `_shard_doc`, `search_after` and `fields` answers
//! `hits.hits[]` (`_id`, `sort`, `fields` as lists) and a new `pit_id` each time (the old one is
//! then refused, so the client must use the latest), and `DELETE /_pit` closes it. With a
//! [`Script::prefix`], every request must go under that path (a cluster behind a proxy).
//!
//! Role: serve connector (test)

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};

use crate::Dialect;

/// One index: its fields (name, JDBC type name), its documents' rows and their identifiers
/// (`_id`, `<index>-<n>` by default).
#[derive(Debug, Clone)]
pub struct Index {
    pub name: String,
    pub fields: Vec<(String, String)>,
    pub rows: Vec<Vec<Value>>,
    pub ids: Vec<String>,
}

impl Index {
    pub fn new(name: &str, fields: &[(&str, &str)], rows: &[Vec<Value>]) -> Self {
        Self {
            name: name.into(),
            fields: fields
                .iter()
                .map(|(n, t)| (n.to_string(), t.to_string()))
                .collect(),
            rows: rows.to_vec(),
            ids: (1..=rows.len()).map(|i| format!("{name}-{i}")).collect(),
        }
    }
}

/// The sign-in the server asks for.
#[derive(Debug, Clone)]
pub enum Auth {
    None,
    Basic {
        user: String,
        password: String,
    },
    /// An access key id, its secret, and the region signatures must name.
    Aws {
        id: String,
        secret: String,
        region: String,
    },
}

/// A raw answer to a request body, in place of the scripted ones: its HTTP status and body.
pub type Raw = Arc<dyn Fn(&str) -> Option<(u16, String)> + Send + Sync>;

/// The server's indexes and sign-in.
#[derive(Clone)]
pub struct Script {
    pub indexes: Vec<Index>,
    pub auth: Auth,
    pub raw: Option<Raw>,
    pub dialect: Dialect,
    /// The path every request must go under (`/es`; empty: none).
    pub prefix: String,
}

impl Script {
    /// An OpenSearch cluster.
    pub fn new(indexes: Vec<Index>, auth: Auth) -> Self {
        Self {
            indexes,
            auth,
            raw: None,
            dialect: Dialect::OpenSearch,
            prefix: String::new(),
        }
    }

    /// An Elasticsearch cluster (the fields' types are Elasticsearch's mapping types).
    pub fn elasticsearch(indexes: Vec<Index>, auth: Auth) -> Self {
        Self {
            dialect: Dialect::Elasticsearch,
            ..Self::new(indexes, auth)
        }
    }
}

/// What the server saw.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// The statements of requests that passed the sign-in.
    pub queries: Vec<String>,
    /// Each statement's `fetch_size`, if any.
    pub fetch_sizes: Vec<Option<u64>>,
    /// The cursors asked for (later pages).
    pub pages: Vec<String>,
    /// The cursors closed.
    pub closed: Vec<String>,
    /// Each request's sign-in: whether it passed.
    pub sign_ins: Vec<bool>,
    /// Each request's `Authorization` header (empty: none).
    pub authorizations: Vec<String>,
    /// Each request's method and path (`POST /es/_sql`).
    pub paths: Vec<String>,
    /// The indexes a point in time was opened on.
    pub pits_opened: Vec<String>,
    /// The points in time closed.
    pub pits_closed: Vec<String>,
    /// The bodies of the searches (`POST /_search`).
    pub searches: Vec<Value>,
}

#[derive(Default)]
struct State {
    seen: Seen,
    /// Open cursors: the columns' count is fixed; the rows left and the page size.
    cursors: HashMap<String, (Vec<Vec<Value>>, usize)>,
    /// Open points in time: their latest id and index.
    pits: HashMap<String, String>,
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

    pub fn seen(&self) -> Seen {
        lock(&self.state).seen.clone()
    }

    /// The points in time still open.
    pub fn open_pits(&self) -> usize {
        lock(&self.state).pits.len()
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
    let state = Arc::new(Mutex::new(State::default()));
    let s2 = Arc::clone(&state);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (script, state) = (script.clone(), Arc::clone(&s2));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(conn, &script, &state);
            });
        }
    });
    Ok(FakeServer { port, state })
}

/// One request as read.
struct Received {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Received {
    fn header(&self, n: &str) -> String {
        self.headers
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }
}

fn serve(conn: TcpStream, script: &Script, state: &Mutex<State>) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut out = conn.try_clone()?;
    let mut r = BufReader::new(conn);
    loop {
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let method = line.split_whitespace().next().unwrap_or("").to_string();
        let target = line.split_whitespace().nth(1).unwrap_or("").to_string();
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
        let mut req = Received {
            method,
            target,
            headers,
            body: Vec::new(),
        };
        let len = req
            .header("content-length")
            .parse::<usize>()
            .unwrap_or(0)
            .min(16 << 20);
        req.body = vec![0; len];
        r.read_exact(&mut req.body)?;
        let (status, body) = answer(&req, script, state);
        let head = format!(
            "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=UTF-8\r\nContent-Length: {}\r\n\r\n",
            if status == 200 { "OK" } else { "Error" },
            body.len()
        );
        out.write_all(head.as_bytes())?;
        out.write_all(body.as_bytes())?;
    }
}

/// Whether the request signs in as the script asks.
fn signed_in(req: &Received, auth: &Auth) -> bool {
    let given = req.header("authorization");
    match auth {
        Auth::None => true,
        Auth::Basic { user, password } => {
            given
                == format!(
                    "Basic {}",
                    base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"))
                )
        }
        Auth::Aws { id, secret, region } => aws_ok(req, &given, id, secret, region),
    }
}

/// Recomputes the request's SigV4 signature with the script's key, from the headers it names.
fn aws_ok(req: &Received, given: &str, id: &str, secret: &str, region: &str) -> bool {
    let Some(rest) = given.strip_prefix("AWS4-HMAC-SHA256 Credential=") else {
        return false;
    };
    let mut parts = rest.split(',');
    let (Some(credential), Some(signed)) = (parts.next(), parts.next()) else {
        return false;
    };
    let Some(signed) = signed.trim().strip_prefix("SignedHeaders=") else {
        return false;
    };
    let date = req.header("x-amz-date");
    let payload = bicraft_sigv4::sha256_hex(&req.body);
    if req.header("x-amz-content-sha256") != payload
        || !credential.starts_with(&format!("{id}/"))
        || !credential.ends_with(&format!("/{region}/es/aws4_request"))
    {
        return false;
    }
    let headers: Vec<(String, String)> = signed
        .split(';')
        .map(|n| (n.to_string(), req.header(n)))
        .collect();
    let headers: Vec<(&str, &str)> = headers.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
    let (path, query) = req.target.split_once('?').unwrap_or((&req.target, ""));
    let query: Vec<(&str, &str)> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| p.split_once('=').unwrap_or((p, "")))
        .collect();
    let session = req.header("x-amz-security-token");
    let Ok(key) = bicraft_sigv4::AccessKey::new(
        id,
        secret,
        Some(&session).filter(|s| !s.is_empty()).map(|s| s.as_str()),
    ) else {
        return false;
    };
    let scope = bicraft_sigv4::Scope {
        date_time: &date,
        region,
        service: "es",
    };
    let request = bicraft_sigv4::Request {
        method: &req.method,
        path,
        query: &query,
        headers: &headers,
        payload_hash: &payload,
    };
    bicraft_sigv4::sign(&key, &scope, &request).is_ok_and(|s| s.authorization == given)
}

fn error(d: Dialect, status: u16, kind: &str, reason: &str, details: &str) -> (u16, String) {
    let body = match d {
        Dialect::OpenSearch => {
            json!({"error": {"reason": reason, "details": details, "type": kind}, "status": status})
        }
        Dialect::Elasticsearch => {
            let reason = if details.is_empty() {
                reason.to_string()
            } else {
                format!("{reason} [{details}]")
            };
            json!({"error": {"root_cause": [{"type": kind, "reason": reason}], "type": kind, "reason": reason}, "status": status})
        }
    };
    (status, body.to_string())
}

fn answer(req: &Received, script: &Script, state: &Mutex<State>) -> (u16, String) {
    let d = script.dialect;
    let ok = signed_in(req, &script.auth);
    {
        let mut s = lock(state);
        s.seen.sign_ins.push(ok);
        s.seen.authorizations.push(req.header("authorization"));
    }
    if !ok {
        // The refusal quotes what was sent (the decoded user and password, the session token),
        // as a careless proxy might, so the tests can check that the client scrubs its errors.
        let sent = req
            .header("authorization")
            .strip_prefix("Basic ")
            .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b.trim()).ok())
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        let token = req.header("x-amz-security-token");
        return match script.auth {
            Auth::Aws { .. } => (
                403,
                json!({"message": format!("The request signature we calculated does not match the signature you provided (token {token}).")})
                    .to_string(),
            ),
            _ => error(d, 401, "security_exception", "Authentication finally failed", &format!("sent {sent}")),
        };
    }
    let full = req.target.split('?').next().unwrap_or("");
    lock(state).seen.paths.push(format!("{} {full}", req.method));
    let Some(path) = full
        .strip_prefix(script.prefix.as_str())
        .filter(|p| p.starts_with('/'))
    else {
        return error(d, 404, "not_found", "no handler outside the proxy prefix", full);
    };
    let text = String::from_utf8_lossy(&req.body).into_owned();
    if let Some(raw) = &script.raw
        && let Some(a) = raw(&text)
    {
        return a;
    }
    let body = if text.trim().is_empty() {
        json!({})
    } else {
        let Ok(body) = serde_json::from_str::<Value>(&text) else {
            return error(d, 400, "JsonParseException", "Invalid request body", "");
        };
        body
    };
    if d == Dialect::Elasticsearch
        && let Some(a) = search_api(req, path, &body, script, state)
    {
        return a;
    }
    let (sql_path, format, close_path) = match d {
        Dialect::OpenSearch => ("/_plugins/_sql", "format=jdbc", "/_plugins/_sql/close"),
        Dialect::Elasticsearch => ("/_sql", "format=json", "/_sql/close"),
    };
    if path == close_path {
        let c = body
            .get("cursor")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut s = lock(state);
        let found = s.cursors.remove(&c).is_some();
        s.seen.closed.push(c);
        return (200, json!({"succeeded": found}).to_string());
    }
    if path != sql_path || !req.target.contains(format) {
        return error(d, 400, "IllegalArgumentException", "unexpected request", path);
    }
    if let Some(c) = body.get("cursor").and_then(Value::as_str) {
        let mut s = lock(state);
        s.seen.pages.push(c.to_string());
        let Some((rows, size)) = s.cursors.remove(c) else {
            return error(d, 400, "IllegalArgumentException", "Invalid cursor", c);
        };
        return page(d, &mut s, None, rows, Some(size));
    }
    let query = body
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let fetch = body.get("fetch_size").and_then(Value::as_u64);
    let mut s = lock(state);
    s.seen.queries.push(query.clone());
    s.seen.fetch_sizes.push(fetch);
    match run(d, &query, &script.indexes) {
        Ok((schema, rows)) => page(
            d,
            &mut s,
            Some(schema),
            rows,
            fetch.and_then(|f| usize::try_from(f).ok()).filter(|f| *f > 0),
        ),
        Err(e) => e,
    }
}

/// The first `size` rows (all without a size) and a cursor over the rest.
fn page(
    d: Dialect,
    s: &mut State,
    schema: Option<Vec<(String, String)>>,
    mut rows: Vec<Vec<Value>>,
    size: Option<usize>,
) -> (u16, String) {
    let total = rows.len();
    let rest = match size {
        Some(n) if rows.len() > n => rows.split_off(n),
        _ => Vec::new(),
    };
    let (columns_key, rows_key) = match d {
        Dialect::OpenSearch => ("schema", "datarows"),
        Dialect::Elasticsearch => ("columns", "rows"),
    };
    let mut out = serde_json::Map::new();
    if let Some(schema) = schema {
        out.insert(
            columns_key.into(),
            Value::Array(
                schema
                    .iter()
                    .map(|(n, t)| json!({"name": n, "type": t}))
                    .collect(),
            ),
        );
        if d == Dialect::OpenSearch {
            out.insert("total".into(), json!(total));
            out.insert("size".into(), json!(rows.len()));
            out.insert("status".into(), json!(200));
        }
    }
    out.insert(
        rows_key.into(),
        Value::Array(rows.into_iter().map(Value::Array).collect()),
    );
    if let (false, Some(n)) = (rest.is_empty(), size) {
        s.next += 1;
        let c = format!("fakecursor{}", s.next);
        s.cursors.insert(c.clone(), (rest, n));
        out.insert("cursor".into(), json!(c));
    }
    (200, Value::Object(out).to_string())
}

/// A `LIKE` pattern's match: `%` any run, `_` one character.
fn like(pattern: &[char], text: &[char]) -> bool {
    match (pattern.first(), text.first()) {
        (None, None) => true,
        (Some('%'), _) => {
            like(pattern.get(1..).unwrap_or(&[]), text)
                || (!text.is_empty() && like(pattern, text.get(1..).unwrap_or(&[])))
        }
        (Some('_'), Some(_)) => like(pattern.get(1..).unwrap_or(&[]), text.get(1..).unwrap_or(&[])),
        (Some(p), Some(t)) if p == t => like(pattern.get(1..).unwrap_or(&[]), text.get(1..).unwrap_or(&[])),
        _ => false,
    }
}

fn unquote(t: &str) -> String {
    t.trim().trim_matches(['`', '"']).to_string()
}

type Answered = Result<(Vec<(String, String)>, Vec<Vec<Value>>), (u16, String)>;

fn run(d: Dialect, query: &str, indexes: &[Index]) -> Answered {
    let cols = |names: &[&str]| {
        names
            .iter()
            .map(|n| (n.to_string(), "keyword".to_string()))
            .collect()
    };
    if d == Dialect::Elasticsearch && query == "SHOW TABLES" {
        let rows = indexes
            .iter()
            .map(|i| {
                vec![
                    json!("fake-cluster"),
                    json!(i.name),
                    json!("TABLE"),
                    json!("INDEX"),
                ]
            })
            .collect();
        return Ok((cols(&["catalog", "name", "type", "kind"]), rows));
    }
    if d == Dialect::Elasticsearch
        && let Some(name) = query.strip_prefix("SHOW COLUMNS FROM ")
    {
        let name = unquote(name);
        let rows = indexes
            .iter()
            .filter(|i| i.name == name)
            .flat_map(|i| &i.fields)
            .map(|(f, t)| vec![json!(f), json!(t.to_ascii_uppercase()), json!(t)])
            .collect();
        return Ok((cols(&["column", "type", "mapping"]), rows));
    }
    if d == Dialect::Elasticsearch && !query.starts_with("SELECT ") {
        return Err(error(
            d,
            400,
            "parsing_exception",
            "line 1:1: mismatched input",
            query,
        ));
    }
    if query == "SHOW TABLES LIKE %" {
        let rows = indexes
            .iter()
            .map(|i| {
                vec![
                    json!("fake-cluster"),
                    Value::Null,
                    json!(i.name),
                    json!("BASE TABLE"),
                ]
            })
            .collect();
        return Ok((
            cols(&["TABLE_CAT", "TABLE_SCHEM", "TABLE_NAME", "TABLE_TYPE"]),
            rows,
        ));
    }
    if let Some(p) = query
        .strip_prefix("DESCRIBE TABLES LIKE '")
        .and_then(|r| r.strip_suffix('\''))
    {
        let pattern: Vec<char> = p.replace("''", "'").chars().collect();
        let mut rows = Vec::new();
        for i in indexes {
            let name: Vec<char> = i.name.chars().collect();
            if like(&pattern, &name) {
                for (f, t) in &i.fields {
                    rows.push(vec![
                        json!("fake-cluster"),
                        Value::Null,
                        json!(i.name),
                        json!(f),
                        Value::Null,
                        json!(t),
                    ]);
                }
            }
        }
        return Ok((
            cols(&[
                "TABLE_CAT",
                "TABLE_SCHEM",
                "TABLE_NAME",
                "COLUMN_NAME",
                "DATA_TYPE",
                "TYPE_NAME",
            ]),
            rows,
        ));
    }
    let Some(rest) = query.strip_prefix("SELECT ") else {
        return Err(error(d, 400, "SyntaxCheckException", "Invalid SQL query", query));
    };
    let Some((list, rest)) = rest.split_once(" FROM ") else {
        return Err(error(d, 400, "SyntaxCheckException", "Invalid SQL query", query));
    };
    let (table, filter) = match rest.split_once(" WHERE ") {
        Some((t, f)) => (unquote(t), Some(f)),
        None => (unquote(rest), None),
    };
    let Some(index) = indexes.iter().find(|i| i.name == table) else {
        return Err(error(
            d,
            404,
            "IndexNotFoundException",
            "Error occurred in OpenSearch engine: no such index [missing]",
            &format!("no such index [{table}]"),
        ));
    };
    let mut at = Vec::new();
    let mut schema = Vec::new();
    for c in list.split(", ") {
        let c = unquote(c);
        let Some(i) = index.fields.iter().position(|(f, _)| *f == c) else {
            return Err(error(
                d,
                400,
                "SemanticCheckException",
                "can't resolve Symbol",
                &c,
            ));
        };
        at.push(i);
        schema.push(index.fields.get(i).cloned().unwrap_or_default());
    }
    let mut tests: Vec<(usize, bool)> = Vec::new();
    for t in filter.into_iter().flat_map(|f| f.split(" AND ")) {
        let (c, null) = match (t.strip_suffix(" IS NOT NULL"), t.strip_suffix(" IS NULL")) {
            (Some(c), _) => (c, false),
            (None, Some(c)) => (c, true),
            _ => return Err(error(d, 400, "SyntaxCheckException", "unsupported condition", t)),
        };
        let c = unquote(c);
        let Some(i) = index.fields.iter().position(|(f, _)| *f == c) else {
            return Err(error(
                d,
                400,
                "SemanticCheckException",
                "can't resolve Symbol",
                &c,
            ));
        };
        tests.push((i, null));
    }
    let rows: Vec<Vec<Value>> = index
        .rows
        .iter()
        .filter(|r| {
            tests
                .iter()
                .all(|(i, null)| r.get(*i).is_none_or(Value::is_null) == *null)
        })
        .map(|r| {
            at.iter()
                .map(|i| r.get(*i).cloned().unwrap_or(Value::Null))
                .collect()
        })
        .collect();
    // the SQL API refuses a field with several values (field_multi_value_leniency false); this
    // wording is the fake's own
    if d == Dialect::Elasticsearch
        && let Some((_, (name, _))) = schema
            .iter()
            .enumerate()
            .find(|(i, _)| rows.iter().any(|r| r.get(*i).is_some_and(Value::is_array)))
    {
        return Err(error(
            d,
            400,
            "ql_illegal_argument_exception",
            &format!("the field [{name}] has several values"),
            "",
        ));
    }
    Ok((schema, rows))
}

/// `%XX` decoded (the index name of a path segment).
fn decode(segment: &str) -> String {
    let b = segment.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        let hex = b
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (c, hex) {
            (b'%', Some(x)) => {
                out.push(x);
                i += 3;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The search API (Elasticsearch mode): `None` for the SQL endpoints.
fn search_api(
    req: &Received,
    path: &str,
    body: &Value,
    script: &Script,
    state: &Mutex<State>,
) -> Option<(u16, String)> {
    let d = Dialect::Elasticsearch;
    if req.method == "DELETE" && path == "/_pit" {
        let id = body.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let mut s = lock(state);
        let found = s.pits.remove(&id).is_some();
        s.seen.pits_closed.push(id);
        return Some((
            200,
            json!({"succeeded": found, "num_freed": u8::from(found)}).to_string(),
        ));
    }
    if let Some(index) = path.strip_prefix('/').and_then(|p| p.strip_suffix("/_pit")) {
        let index = decode(index);
        if !req.target.contains("keep_alive=") {
            return Some(error(
                d,
                400,
                "action_request_validation_exception",
                "keep_alive is missing",
                "",
            ));
        }
        if !script.indexes.iter().any(|i| i.name == index) {
            return Some(error(
                d,
                404,
                "index_not_found_exception",
                "no such index",
                &index,
            ));
        }
        let mut s = lock(state);
        s.next += 1;
        let id = format!("fakepit{}", s.next);
        s.pits.insert(id.clone(), index.clone());
        s.seen.pits_opened.push(index);
        return Some((200, json!({"id": id}).to_string()));
    }
    if path.ends_with("/_search") && path != "/_search" {
        return Some(error(
            d,
            400,
            "illegal_argument_exception",
            "a search with a point in time names no index",
            path,
        ));
    }
    if path != "/_search" {
        return None;
    }
    let mut s = lock(state);
    s.seen.searches.push(body.clone());
    let pit = body
        .pointer("/pit/id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let Some(name) = s.pits.remove(&pit) else {
        return Some(error(
            d,
            404,
            "search_context_missing_exception",
            "No search context found for id",
            &pit,
        ));
    };
    if body.get("sort") != Some(&json!([{"_shard_doc": "asc"}])) {
        s.pits.insert(pit, name);
        return Some(error(d, 400, "illegal_argument_exception", "unexpected sort", ""));
    }
    let Some(index) = script.indexes.iter().find(|i| i.name == name) else {
        return Some(error(d, 404, "index_not_found_exception", "no such index", &name));
    };
    let size = body.get("size").and_then(Value::as_u64).unwrap_or(10);
    let start = body
        .pointer("/search_after/0")
        .and_then(Value::as_u64)
        .map_or(0, |n| n + 1);
    let asked: Vec<String> = body
        .get("fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f.get("field").and_then(Value::as_str).map(String::from))
        .collect();
    let mut hits = Vec::new();
    for (n, row) in index
        .rows
        .iter()
        .enumerate()
        .skip(usize::try_from(start).unwrap_or(usize::MAX))
    {
        if hits.len() as u64 >= size {
            break;
        }
        let mut fields = serde_json::Map::new();
        for a in &asked {
            let Some(i) = index.fields.iter().position(|(f, _)| f == a) else {
                continue;
            };
            match row.get(i) {
                None | Some(Value::Null) => {}
                Some(Value::Array(v)) => {
                    fields.insert(a.clone(), Value::Array(v.clone()));
                }
                Some(v) => {
                    fields.insert(a.clone(), json!([v]));
                }
            }
        }
        let id = index.ids.get(n).cloned().unwrap_or_default();
        hits.push(json!({"_index": name, "_id": id, "_score": null, "sort": [n], "fields": fields}));
    }
    let new = format!("{pit}r");
    s.pits.insert(new.clone(), name);
    Some((
        200,
        json!({
            "pit_id": new,
            "took": 1,
            "timed_out": false,
            "_shards": {"total": 1, "successful": 1, "skipped": 0, "failed": 0},
            "hits": {"hits": hits},
        })
        .to_string(),
    ))
}
