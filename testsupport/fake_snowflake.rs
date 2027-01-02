//! Test-only fake Snowflake account: a local HTTP/1.1 server answering the SQL API v2
//! (`/api/v2/statements`) in the shapes Snowflake documents publicly (HTTP 200 results with
//! `resultSetMetaData` and partitions, HTTP 202 while a statement runs, HTTP 422 SQL errors).
//!
//! Not a crate: tests include it with `#[path = "../../../testsupport/fake_snowflake.rs"]`.
//! It understands the statements `bicraft-snowflake` writes: `SHOW DATABASES`, `SHOW SCHEMAS IN
//! DATABASE`, the `INFORMATION_SCHEMA.TABLES` listing, `SELECT * … LIMIT 0`, and `SELECT
//! <columns> FROM <table> [WHERE …] [LIMIT n]` (a `WHERE` clause is answered from
//! [`Account::filtered`], keyed by the clause text and its bind values), also grouped
//! (`… GROUP BY <keys>` or `… HAVING COUNT(*) > 0`, with `SUM`, `MIN`, `MAX` and `COUNT`
//! computed from the rows), with `LEFT JOIN (SELECT …) AS … ON …` joined from the fake's own
//! answers to the joined selects; with [`Account::answer`], every `SELECT` is answered by it
//! instead. Every request is recorded.
#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

/// One recorded request.
#[derive(Debug, Clone)]
pub struct Req {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Req {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

/// A column of a fake table: name, `type` (`fixed`, `text`, …), precision, scale.
pub type Col = (String, String, Option<i64>, Option<i64>);

/// A table of the fake account: columns and rows of JSON cells (strings or null).
#[derive(Debug, Clone)]
pub struct FakeTable {
    pub columns: Vec<Col>,
    pub rows: Vec<Vec<Value>>,
    pub kind: String,
}

impl FakeTable {
    pub fn new(columns: &[(&str, &str, Option<i64>, Option<i64>)], rows: Vec<Vec<Value>>) -> Self {
        Self {
            columns: columns
                .iter()
                .map(|(a, b, p, s)| (a.to_string(), b.to_string(), *p, *s))
                .collect(),
            rows,
            kind: "BASE TABLE".into(),
        }
    }
}

/// What the fake account holds and how it behaves.
#[derive(Debug, Clone, Default)]
pub struct Account {
    /// The accepted programmatic access token (others get HTTP 401).
    pub token: String,
    pub warehouse: String,
    /// The user who may sign in with a key pair, as a token names them (`MYORG-ACCT.USER`).
    pub key_user: Option<String>,
    /// `DATABASE.SCHEMA.TABLE` → table.
    pub tables: HashMap<String, FakeTable>,
    /// Polls answered HTTP 202 before the result.
    pub pending_polls: usize,
    /// Rows per result partition (0: one partition).
    pub partition_rows: usize,
    /// Partitions after the first are sent gzip-compressed.
    pub gzip: bool,
    /// The first requests answered HTTP 429.
    pub throttle_first: usize,
    /// Hang up without an answer to this many statements, which were run.
    pub lose_first: usize,
    /// `WHERE` clause (as written) + `|` + bind values joined by `|` → the row indexes it keeps.
    pub filtered: HashMap<String, Vec<usize>>,
    /// Statements that never finish (always HTTP 202).
    pub never_finish: bool,
    /// How long each partition after the first takes to be answered (a slow server).
    pub partition_delay: Duration,
    /// How long the server takes to say the handle of a statement it runs already.
    pub submit_delay: Duration,
    /// Answers every `SELECT` (but the `INFORMATION_SCHEMA` listing) in place of the tables.
    pub answer: Option<SqlAnswer>,
}

/// A statement's answer: from its text and bind values, its columns and rows, or the message of
/// a SQL error.
pub type SqlFn = dyn Fn(&str, &[String]) -> Result<(Vec<Col>, Vec<Vec<Value>>), String> + Send + Sync;

/// [`Account::answer`].
#[derive(Clone)]
pub struct SqlAnswer(pub Arc<SqlFn>);

impl std::fmt::Debug for SqlAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SqlAnswer")
    }
}

struct Stmt {
    polls_left: usize,
    columns: Vec<Col>,
    rows: Vec<Vec<Value>>,
    failed: Option<(String, String)>,
}

struct State {
    acct: Account,
    stmts: HashMap<String, Stmt>,
    next_id: usize,
    served: usize,
}

pub struct FakeServer {
    pub base: String,
    pub requests: Arc<Mutex<Vec<Req>>>,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    port: u16,
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

static IDS: AtomicUsize = AtomicUsize::new(1);

impl FakeServer {
    pub fn start(acct: Account) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let state = Arc::new(Mutex::new(State {
            acct,
            stmts: HashMap::new(),
            next_id: IDS.fetch_add(1000, Ordering::SeqCst),
            served: 0,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (r, s, st) = (Arc::clone(&requests), Arc::clone(&state), Arc::clone(&stop));
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                if st.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                let (r, s) = (Arc::clone(&r), Arc::clone(&s));
                let _ =
                    bicraft_env::threads::let_go(std::thread::Builder::new(), move || serve(conn, &r, &s));
            }
        });
        Self {
            base: format!("http://127.0.0.1:{port}"),
            requests,
            state,
            stop,
            port,
        }
    }

    pub fn requests(&self) -> Vec<Req> {
        self.requests.lock().unwrap().clone()
    }

    /// The SQL texts of the statements submitted, in order.
    pub fn statements(&self) -> Vec<String> {
        self.requests()
            .iter()
            .filter(|r| r.method == "POST" && r.path.split('?').next() == Some("/api/v2/statements"))
            .filter_map(|r| {
                r.json()
                    .get("statement")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect()
    }

    pub fn set(&self, f: impl FnOnce(&mut Account)) {
        f(&mut self.state.lock().unwrap().acct);
    }
}

fn serve(conn: TcpStream, requests: &Mutex<Vec<Req>>, state: &Mutex<State>) {
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let len: usize = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    let _ = reader.read_exact(&mut body);
    let req = Req {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    };
    requests.lock().unwrap().push(req.clone());
    if req.method == "POST" && req.path.split('?').next() == Some("/api/v2/statements") {
        let mut st = state.lock().unwrap();
        if st.acct.lose_first > 0 {
            st.acct.lose_first -= 1;
            return;
        }
    }
    let (status, extra, body) = respond(&req, state);
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        401 => "Unauthorized",
        404 => "Not Found",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        _ => "Status",
    };
    let mut out = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    )
    .into_bytes();
    for (k, v) in extra {
        out.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(&body);
    let mut conn = conn;
    let _ = conn.write_all(&out);
    let _ = conn.flush();
}

type Reply = (u16, Vec<(String, String)>, Vec<u8>);

fn reply(status: u16, v: Value) -> Reply {
    (status, vec![], v.to_string().into_bytes())
}

fn api_error(status: u16, code: &str, message: &str) -> Reply {
    reply(status, json!({"code": code, "message": message}))
}

/// `"a"."b"."c"` → `a.b.c` (double quotes doubled inside a name).
fn ident_path(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    let mut inside = false;
    while let Some(c) = chars.next() {
        match c {
            '"' if inside && chars.peek() == Some(&'"') => {
                chars.next();
                out.push('"');
            }
            '"' => inside = !inside,
            c => out.push(c),
        }
    }
    out
}

fn respond(req: &Req, state: &Mutex<State>) -> Reply {
    let mut st = state.lock().unwrap();
    st.served += 1;
    if st.served <= st.acct.throttle_first {
        return (
            429,
            vec![("Retry-After".into(), "0".into())],
            json!({"code": "000429", "message": "too many requests"})
                .to_string()
                .into_bytes(),
        );
    }
    let said = req
        .header("authorization")
        .and_then(|h| h.strip_prefix("Bearer "));
    let known = match req.header("x-snowflake-authorization-token-type") {
        Some("PROGRAMMATIC_ACCESS_TOKEN") => said == Some(st.acct.token.as_str()),
        // (its signature is checked by the connector's own tests)
        Some("KEYPAIR_JWT") => said
            .and_then(|jwt| jwt.split('.').nth(1))
            .and_then(|c| bicraft_env::encode::unbase64(&c.replace('-', "+").replace('_', "/")))
            .and_then(|c| serde_json::from_slice::<Value>(&c).ok())
            .is_some_and(|c| c["sub"].as_str().map(str::to_string) == st.acct.key_user),
        _ => false,
    };
    if !known {
        return api_error(401, "390303", "Invalid OAuth access token.");
    }
    let (path, query) = req.path.split_once('?').unwrap_or((req.path.as_str(), ""));
    if req.method == "POST" && path == "/api/v2/statements" {
        let b = req.json();
        if b["warehouse"].as_str() != Some(st.acct.warehouse.as_str()) {
            return api_error(
                422,
                "000606",
                "No active warehouse selected in the current session.",
            );
        }
        let sql = b["statement"].as_str().unwrap_or("").to_string();
        let mut binds: Vec<(usize, String)> = b["bindings"]
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| Some((k.parse().ok()?, v["value"].as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        binds.sort();
        let binds: Vec<String> = binds.into_iter().map(|(_, v)| v).collect();
        let id = format!("01b{}-0000", st.next_id);
        st.next_id += 1;
        let (columns, rows, failed) = run_sql(&st.acct, &sql, &binds);
        let polls_left = if st.acct.never_finish {
            usize::MAX
        } else {
            st.acct.pending_polls
        };
        st.stmts.insert(
            id.clone(),
            Stmt {
                polls_left,
                columns,
                rows,
                failed,
            },
        );
        let acct = st.acct.clone();
        drop(st);
        std::thread::sleep(acct.submit_delay);
        let mut st = state.lock().unwrap();
        return statement(&id, st.stmts.get_mut(&id).unwrap(), &acct);
    }
    if let Some(rest) = path.strip_prefix("/api/v2/statements/") {
        let parts: Vec<&str> = rest.split('/').collect();
        let acct = st.acct.clone();
        match (req.method.as_str(), parts.as_slice()) {
            ("GET", [id]) => {
                let Some(s) = st.stmts.get_mut(*id) else {
                    return api_error(404, "000709", "Statement not found.");
                };
                if let Some(n) = query.strip_prefix("partition=") {
                    let n: usize = n.parse().unwrap_or(0);
                    if n > 0 {
                        std::thread::sleep(acct.partition_delay);
                    }
                    let rows = partition_of(&s.rows, acct.partition_rows, n);
                    let body = json!({"data": rows}).to_string().into_bytes();
                    if acct.gzip && n > 0 {
                        let mut enc =
                            flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
                        enc.write_all(&body).unwrap();
                        return (
                            200,
                            vec![("Content-Encoding".into(), "gzip".into())],
                            enc.finish().unwrap(),
                        );
                    }
                    return (200, vec![], body);
                }
                s.polls_left = s.polls_left.saturating_sub(1);
                return statement(id, s, &acct);
            }
            ("POST", [id, "cancel"]) => {
                if let Some(s) = st.stmts.get_mut(*id) {
                    s.polls_left = 0;
                    s.failed = Some(("000604".into(), "SQL execution canceled".into()));
                }
                return reply(200, json!({"code": "000604", "message": "canceled"}));
            }
            _ => {}
        }
    }
    api_error(404, "000404", "no such endpoint")
}

type Cols = Vec<Col>;

fn col(n: &str, t: &str) -> Col {
    (n.to_string(), t.to_string(), None, None)
}

fn run_sql(acct: &Account, sql: &str, binds: &[String]) -> (Cols, Vec<Vec<Value>>, Option<(String, String)>) {
    let missing = |name: &str| {
        Some((
            "002003".to_string(),
            format!("SQL compilation error:\nObject '{name}' does not exist or not authorized."),
        ))
    };
    // a page of a listing, of 10,000 names at most, as the service gives them
    let (shown, paged) = sql.split_once(" LIMIT ").unwrap_or((sql, "10000"));
    let (most, from) = paged.split_once(" FROM ").unwrap_or((paged, ""));
    let from = from.trim_matches('\'').replace("''", "'").replace("\\\\", "\\");
    let most = most.parse::<usize>().unwrap_or(0).min(10_000);
    let page = |names: Vec<String>| -> Vec<String> {
        let at = match from.as_str() {
            "" => 0,
            from => names
                .iter()
                .position(|n| n.starts_with(from))
                .map_or(names.len(), |i| i + 1),
        };
        names.into_iter().skip(at).take(most).collect()
    };
    if shown == "SHOW DATABASES" {
        let mut dbs: Vec<String> = acct
            .tables
            .keys()
            .filter_map(|k| k.split('.').next().map(str::to_string))
            .collect();
        dbs.sort();
        dbs.dedup();
        return (
            vec![col("created_on", "timestamp_ltz"), col("name", "text")],
            page(dbs)
                .into_iter()
                .map(|d| vec![json!("1767620710.000000000"), json!(d)])
                .collect(),
            None,
        );
    }
    if let Some(d) = shown.strip_prefix("SHOW SCHEMAS IN DATABASE ") {
        let d = ident_path(d);
        let mut s: Vec<String> = acct
            .tables
            .keys()
            .filter_map(|k| {
                let mut p = k.split('.');
                (p.next()? == d).then(|| p.next().map(str::to_string))?
            })
            .collect();
        s.sort();
        s.dedup();
        return (
            vec![col("created_on", "timestamp_ltz"), col("name", "text")],
            page(s)
                .into_iter()
                .map(|x| vec![json!("1767620710.000000000"), json!(x)])
                .collect(),
            None,
        );
    }
    if sql.contains(".INFORMATION_SCHEMA.TABLES") {
        let db = ident_path(
            sql.split(" FROM ")
                .nth(1)
                .and_then(|r| r.split(".INFORMATION_SCHEMA").next())
                .unwrap_or(""),
        );
        let schema = binds.first().cloned().unwrap_or_default();
        let mut rows: Vec<(String, String)> = acct
            .tables
            .iter()
            .filter_map(|(k, t)| {
                let p: Vec<&str> = k.split('.').collect();
                (p.len() == 3 && p[0] == db && p[1] == schema).then(|| (p[2].to_string(), t.kind.clone()))
            })
            .collect();
        rows.sort();
        return (
            vec![col("TABLE_NAME", "text"), col("TABLE_TYPE", "text")],
            rows.into_iter().map(|(n, k)| vec![json!(n), json!(k)]).collect(),
            None,
        );
    }
    if let Some(SqlAnswer(f)) = &acct.answer
        && sql.starts_with("SELECT ")
    {
        return match f(sql, binds) {
            Ok((c, r)) => (c, r, None),
            Err(e) => (vec![], vec![], Some(("001003".into(), e))),
        };
    }
    if let Some(rest) = sql.strip_prefix("SELECT ") {
        let (cols, rest) = rest.split_once(" FROM ").unwrap_or(("*", ""));
        let (table, mut tail) = match rest.find(' ') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        let name = ident_path(table);
        let Some(t) = acct.tables.get(&name) else {
            return (vec![], vec![], missing(&name));
        };
        let mut limit = None;
        if let Some(i) = tail.find(" LIMIT ") {
            limit = tail[i + 7..].trim().parse::<usize>().ok();
            tail = &tail[..i];
        }
        let mut group: Option<Vec<String>> = None;
        if let Some(i) = tail.find(" GROUP BY ") {
            group = Some(tail[i + 10..].split(", ").map(ident_path).collect());
            tail = &tail[..i];
        } else if let Some(i) = tail.find(" HAVING COUNT(*) > 0") {
            group = Some(Vec::new());
            tail = &tail[..i];
        }
        // `LEFT JOIN (SELECT …) AS "bicraft_joinN" ON …`: the joined selects bind first
        let (joins, rest) = match fake_joins(tail) {
            Ok(j) => j,
            Err(e) => return (vec![], vec![], Some(("001003".into(), e))),
        };
        tail = rest;
        let mut binds = binds;
        let mut right: Vec<(FakeTable, Vec<(String, String)>)> = Vec::new();
        for (inner, on) in joins {
            let n = inner.matches('?').count().min(binds.len());
            let (mine, others) = binds.split_at(n);
            binds = others;
            let (columns, rows, err) = run_sql(acct, &inner, mine);
            if err.is_some() {
                return (vec![], vec![], err);
            }
            right.push((
                FakeTable {
                    columns,
                    rows,
                    kind: String::new(),
                },
                on,
            ));
        }
        let mut keep: Vec<usize> = (0..t.rows.len()).collect();
        if let Some(w) = tail.strip_prefix(" WHERE ") {
            let key = format!("{w}|{}", binds.join("|"));
            // `"C" IS NOT NULL [AND …]` is answered from the rows
            let not_null: Option<Vec<usize>> = w
                .split(" AND ")
                .map(|c| {
                    let n = ident_path(c.strip_suffix(" IS NOT NULL")?);
                    t.columns.iter().position(|x| x.0 == n)
                })
                .collect();
            match acct.filtered.get(&key) {
                Some(k) => keep = k.clone(),
                None if not_null.is_some() => {
                    let cols = not_null.unwrap_or_default();
                    keep.retain(|&r| cols.iter().all(|&c| !t.rows[r][c].is_null()));
                }
                None => {
                    return (
                        vec![],
                        vec![],
                        Some(("001003".into(), format!("fake: no rows scripted for {key}"))),
                    );
                }
            }
        }
        if let Some(n) = limit {
            keep.truncate(n);
        }
        let joined;
        let t = if right.is_empty() {
            t
        } else {
            let mut j = FakeTable {
                columns: t.columns.clone(),
                rows: keep.iter().filter_map(|&r| t.rows.get(r).cloned()).collect(),
                kind: String::new(),
            };
            for (r, on) in &right {
                j = fake_left_join(&j, r, on);
            }
            keep = (0..j.rows.len()).collect();
            joined = j;
            &joined
        };
        if let Some(keys) = group {
            let rows: Vec<&Vec<Value>> = keep.iter().filter_map(|&r| t.rows.get(r)).collect();
            let typed = |f: &str, c: Option<&Col>, x: &[f64]| -> (Col, Value) {
                let x = x.first().copied().unwrap_or(0.0);
                match (f, c) {
                    ("SUM", Some((_, ty, _, scale))) if ty == "fixed" => {
                        let s = scale.unwrap_or(0).max(0) as usize;
                        (
                            ("".into(), "fixed".into(), Some(38), Some(s as i64)),
                            json!(format!("{x:.s$}")),
                        )
                    }
                    ("SUM", _) => (("".into(), "real".into(), None, None), json!(format!("{x}"))),
                    _ => (
                        ("".into(), "fixed".into(), Some(18), Some(0)),
                        json!(format!("{}", x as i64)),
                    ),
                }
            };
            return match fake_grouped(
                cols,
                &keys,
                &t.columns,
                &|c: &Col| c.0.clone(),
                rows,
                &typed,
                &rename,
            ) {
                Ok((c, r)) => (c, r, None),
                Err(e) => (vec![], vec![], Some(("000904".into(), e))),
            };
        }
        let idx: Vec<(usize, Option<String>)> = if cols == "*" {
            (0..t.columns.len()).map(|i| (i, None)).collect()
        } else {
            let mut v = Vec::new();
            for c in cols.split(", ") {
                let (c, alias) = match c.split_once(" AS ") {
                    Some((c, a)) => (c, Some(ident_path(a))),
                    None => (c, None),
                };
                let n = ident_path(c);
                match t.columns.iter().position(|(x, ..)| *x == n) {
                    Some(i) => v.push((i, alias)),
                    None => {
                        return (
                            vec![],
                            vec![],
                            Some((
                                "000904".into(),
                                format!(
                                    "SQL compilation error: error line 1 at position 7\ninvalid identifier '\"{n}\"'"
                                ),
                            )),
                        );
                    }
                }
            }
            v
        };
        let columns = idx
            .iter()
            .map(|(i, alias)| {
                let mut c = t.columns[*i].clone();
                if let Some(a) = alias {
                    rename(&mut c, a);
                }
                c
            })
            .collect();
        let rows = keep
            .iter()
            .filter_map(|&r| t.rows.get(r))
            .map(|r| idx.iter().map(|(i, _)| r[*i].clone()).collect())
            .collect();
        return (columns, rows, None);
    }
    (
        vec![],
        vec![],
        Some((
            "001003".into(),
            format!("SQL compilation error: fake cannot run {sql}"),
        )),
    )
}

/// A joined `SELECT` and its `ON` pairs (left column, right column).
type FakeJoin = (String, Vec<(String, String)>);

/// The joins at the start of `tail` (each the joined `SELECT` and its `ON` pairs: left column,
/// right column), and what follows them.
fn fake_joins(mut tail: &str) -> Result<(Vec<FakeJoin>, &str), String> {
    let mut out = Vec::new();
    while let Some(r) = tail.strip_prefix(" LEFT JOIN (") {
        let (mut depth, mut quoted, mut close) = (0usize, false, None);
        for (i, c) in r.char_indices() {
            match c {
                '"' | '\'' => quoted = !quoted,
                '(' if !quoted => depth += 1,
                ')' if !quoted && depth == 0 => {
                    close = Some(i);
                    break;
                }
                ')' if !quoted => depth -= 1,
                _ => {}
            }
        }
        let close = close.ok_or("fake: unclosed join")?;
        let inner = r[..close].to_string();
        let after = &r[close + 1..];
        let on_at = after.find(" ON ").ok_or("fake: join without ON")?;
        let on_text = &after[on_at + 4..];
        let end = [" LEFT JOIN (", " WHERE ", " GROUP BY ", " HAVING ", " LIMIT "]
            .iter()
            .filter_map(|m| on_text.find(m))
            .min()
            .unwrap_or(on_text.len());
        let pairs = on_text[..end]
            .split(" AND ")
            .map(|p| {
                let (l, r) = p.split_once(" = ").ok_or("fake: join condition")?;
                Ok((ident_path(l), ident_path(r)))
            })
            .collect::<Result<Vec<_>, &str>>()?;
        out.push((inner, pairs));
        tail = &on_text[end..];
    }
    Ok((out, tail))
}

/// `left LEFT JOIN right ON` the `on` pairs (left column, right column): null keys never match.
fn fake_left_join(left: &FakeTable, right: &FakeTable, on: &[(String, String)]) -> FakeTable {
    let ix = |cols: &[Col], n: &str| cols.iter().position(|c| c.0 == n).unwrap();
    let pairs: Vec<(usize, usize)> = on
        .iter()
        .map(|(l, r)| (ix(&left.columns, l), ix(&right.columns, r)))
        .collect();
    let equal = |a: &Value, b: &Value| match (fake_number(a), fake_number(b)) {
        _ if a.is_null() || b.is_null() => false,
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    };
    let mut rows = Vec::new();
    for l in &left.rows {
        let mut matched = false;
        for r in &right.rows {
            if pairs.iter().all(|(a, b)| equal(&l[*a], &r[*b])) {
                matched = true;
                rows.push(l.iter().chain(r.iter()).cloned().collect());
            }
        }
        if !matched {
            let mut row = l.clone();
            row.extend(std::iter::repeat_n(Value::Null, right.columns.len()));
            rows.push(row);
        }
    }
    FakeTable {
        columns: left.columns.iter().chain(&right.columns).cloned().collect(),
        rows,
        kind: String::new(),
    }
}

fn partition_of(rows: &[Vec<Value>], size: usize, n: usize) -> Vec<Vec<Value>> {
    if size == 0 {
        return if n == 0 { rows.to_vec() } else { vec![] };
    }
    rows.iter().skip(n * size).take(size).cloned().collect()
}

fn partition_count(rows: usize, size: usize) -> usize {
    if size == 0 || rows == 0 {
        1
    } else {
        rows.div_ceil(size)
    }
}

fn statement(id: &str, s: &mut Stmt, acct: &Account) -> Reply {
    if s.polls_left > 0 {
        return reply(
            202,
            json!({
                "code": "333334",
                "message": "Asynchronous execution in progress.",
                "statementHandle": id,
                "statementStatusUrl": format!("/api/v2/statements/{id}"),
            }),
        );
    }
    if let Some((code, msg)) = &s.failed {
        return reply(
            422,
            json!({"code": code, "sqlState": "42S02", "message": msg, "statementHandle": id}),
        );
    }
    let total = partition_count(s.rows.len(), acct.partition_rows);
    let row_type: Vec<Value> = s
        .columns
        .iter()
        // a type written `text en-ci` carries the collation after the space
        .map(|(n, t, p, sc)| {
            let (t, collation) = t.split_once(' ').map_or((t.as_str(), None), |(t, c)| (t, Some(c)));
            json!({"name": n, "type": t, "precision": p, "scale": sc, "nullable": true, "collation": collation})
        })
        .collect();
    let info: Vec<Value> = (0..total)
        .map(|n| json!({"rowCount": partition_of(&s.rows, acct.partition_rows, n).len()}))
        .collect();
    reply(
        200,
        json!({
            "code": "090001",
            "sqlState": "00000",
            "message": "Statement executed successfully.",
            "statementHandle": id,
            "statementStatusUrl": format!("/api/v2/statements/{id}"),
            "resultSetMetaData": {
                "numRows": s.rows.len(),
                "format": "jsonv2",
                "partitionInfo": info,
                "rowType": row_type,
            },
            "data": partition_of(&s.rows, acct.partition_rows, 0),
        }),
    )
}

/// A number of a cell (the API sends numbers as text).
fn fake_number(v: &Value) -> Option<f64> {
    match v {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// One select item of a grouped statement: a key column, or `FUNC(arg) AS alias`.
fn fake_item(item: &str) -> (Option<(String, String)>, String) {
    match item.split_once(" AS ") {
        Some((call, alias)) => {
            let (f, arg) = call.split_once('(').unwrap_or((call, ""));
            let arg = arg.strip_suffix(')').unwrap_or(arg);
            (Some((f.to_string(), arg.to_string())), ident_path(alias))
        }
        None => (None, ident_path(item)),
    }
}

/// The column and the value of an aggregate (function, source column, the values' numbers).
type FakeTyped<C> = dyn Fn(&str, Option<&C>, &[f64]) -> (C, Value);
/// Columns and rows of a grouped answer.
type FakeGrouped<C> = (Vec<C>, Vec<Vec<Value>>);

/// The fake's `GROUP BY`: `kept` rows of a table grouped by the `keys` (groups in order of first
/// appearance), the select `items` computed per group; with no key, no group for no row.
fn fake_grouped<C: Clone>(
    items: &str,
    keys: &[String],
    columns: &[C],
    name_of: &dyn Fn(&C) -> String,
    rows: Vec<&Vec<Value>>,
    typed: &FakeTyped<C>,
    set_name: &dyn Fn(&mut C, &str),
) -> Result<FakeGrouped<C>, String> {
    let at = |n: &str| {
        columns
            .iter()
            .position(|c| name_of(c).eq_ignore_ascii_case(n))
            .ok_or_else(|| format!("unknown column {n}"))
    };
    let key_ix: Vec<usize> = keys.iter().map(|k| at(k)).collect::<Result<_, _>>()?;
    let mut groups: Vec<(Vec<Value>, Vec<&Vec<Value>>)> = Vec::new();
    for r in rows {
        let key: Vec<Value> = key_ix.iter().map(|&i| r[i].clone()).collect();
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, m)) => m.push(r),
            None => groups.push((key, vec![r])),
        }
    }
    let parsed: Vec<(Option<(String, String)>, String)> = items.split(", ").map(fake_item).collect();
    let mut out_cols: Vec<C> = Vec::new();
    let mut out_rows: Vec<Vec<Value>> = vec![Vec::new(); groups.len()];
    for (call, name) in &parsed {
        match call {
            None => {
                let i = at(name)?;
                out_cols.push(columns[i].clone());
                for (row, (_, m)) in out_rows.iter_mut().zip(&groups) {
                    row.push(m[0][i].clone());
                }
            }
            Some((f, arg)) => {
                let src = if arg == "*" {
                    None
                } else {
                    Some(at(&ident_path(arg))?)
                };
                let mut col_type = None;
                for (row, (_, m)) in out_rows.iter_mut().zip(&groups) {
                    let values: Vec<&Value> = match src {
                        Some(i) => m.iter().map(|r| &r[i]).filter(|v| !v.is_null()).collect(),
                        None => m.iter().map(|_| &Value::Bool(true)).collect(),
                    };
                    let nums: Vec<f64> = values.iter().filter_map(|v| fake_number(v)).collect();
                    let (c, v) = match f.as_str() {
                        "COUNT" => typed("COUNT", None, &[values.len() as f64]),
                        "SUM" if values.is_empty() => {
                            let (c, _) = typed("SUM", src.map(|i| &columns[i]), &[0.0]);
                            (c, Value::Null)
                        }
                        "SUM" => typed("SUM", src.map(|i| &columns[i]), &[nums.iter().sum()]),
                        "MIN" | "MAX" => {
                            let c = src.map(|i| columns[i].clone()).ok_or("MIN(*)")?;
                            let mut vs: Vec<&Value> = values.clone();
                            vs.sort_by(|a, b| match (fake_number(a), fake_number(b)) {
                                (Some(x), Some(y)) => x.partial_cmp(&y).unwrap(),
                                _ => a.as_str().cmp(&b.as_str()),
                            });
                            let pick = if f == "MAX" { vs.last() } else { vs.first() };
                            (c, pick.map(|v| (*v).clone()).unwrap_or(Value::Null))
                        }
                        other => return Err(format!("fake cannot compute {other}")),
                    };
                    col_type = Some(c);
                    row.push(v);
                }
                let c = match col_type {
                    Some(c) => c,
                    None => match f.as_str() {
                        "COUNT" => typed("COUNT", None, &[0.0]).0,
                        "SUM" => typed("SUM", src.map(|i| &columns[i]), &[0.0]).0,
                        _ => src.map(|i| columns[i].clone()).ok_or("MIN(*)")?,
                    },
                };
                let mut c = c;
                set_name(&mut c, name);
                out_cols.push(c);
            }
        }
    }
    Ok((out_cols, out_rows))
}

fn rename(c: &mut Col, name: &str) {
    c.0 = name.to_string();
}
