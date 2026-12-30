//! A scripted Amazon Athena endpoint on 127.0.0.1 for tests (feature `fake-server`): it answers
//! AWS's JSON 1.1 protocol (`POST /`, `X-Amz-Target: AmazonAthena.<Operation>`) for
//! *ListDataCatalogs*, *ListDatabases*, *ListTableMetadata* (paged by `NextToken`, in pages of the
//! script's size), *StartQueryExecution* (it reads the `SELECT` the connector writes: the quoted
//! column list or `*`, `FROM "catalog"."database"."table"` and a trailing `LIMIT n`; a `WHERE` or
//! `ORDER BY` is recorded, not applied), *GetQueryExecution* (`RUNNING` for the script's number of
//! polls, then `SUCCEEDED`, or `FAILED` with the table's reason), *GetQueryResults* (the header
//! row of column names first, then the rows, paged) and *StopQueryExecution*. It checks each
//! request's AWS Signature Version 4 as AWS does, recomputed here from the request it received
//! with its own canonicalization and HMAC chain (so a bug of the client's signer is not repeated):
//! the access key id, the credential scope's region and service (`athena`), the signed headers
//! (`content-type`, `host`, `x-amz-date`, `x-amz-target` and, when the script has one, the session
//! token in `x-amz-security-token`), the body's hash and the signature; it answers 403
//! `UnrecognizedClientException` or `InvalidSignatureException` otherwise. Hostile modes send
//! results that are not JSON, a `NextToken` that never changes, or a query that never finishes.
//! Written for these tests from AWS's public API reference; no real Athena is involved.
//!
//! Role: serve connector (test)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aws_lc_rs::{digest, hmac};
use serde_json::{Value, json};

/// A column of a fake table: its name, its Hive type (table metadata) and its Trino type (query
/// results).
#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub hive: String,
    pub result: String,
}

impl Column {
    /// A column whose type is spelled the same both ways (`bigint`).
    pub fn new(name: &str, ty: &str) -> Self {
        Self::typed(name, ty, ty)
    }

    pub fn typed(name: &str, hive: &str, result: &str) -> Self {
        Self {
            name: name.into(),
            hive: hive.into(),
            result: result.into(),
        }
    }
}

/// A fake table or view and its rows (`None`: null).
#[derive(Debug, Clone, Default)]
pub struct Table {
    pub name: String,
    pub view: bool,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Option<String>>>,
    /// A query of the table fails with this reason.
    pub fails: Option<String>,
}

/// A misbehaving answer, for the bounds of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hostile {
    /// GetQueryResults answers are not JSON.
    Garbage,
    /// Listings and results always say there is a next page, with the same token.
    SameToken,
    /// Queries stay `RUNNING`.
    NeverDone,
}

/// The endpoint's credentials, catalogs and how it answers.
#[derive(Debug, Clone)]
pub struct Script {
    pub key_id: String,
    pub secret: String,
    /// The session token every request must carry, if any.
    pub session_token: Option<String>,
    /// The region requests are signed for.
    pub region: String,
    /// Catalogs, each with its databases, each with its tables.
    pub catalogs: Vec<Catalog>,
    /// Items per listing page.
    pub page_size: usize,
    /// Rows per result page (the header row included on the first).
    pub result_page_size: usize,
    /// `RUNNING` answers before a query succeeds.
    pub running_polls: usize,
    pub hostile: Option<Hostile>,
}

/// A catalog's name and its databases, each a name and its tables.
pub type Catalog = (String, Vec<(String, Vec<Table>)>);

impl Script {
    /// A script in `us-east-1` whose catalogs are `catalogs`.
    pub fn new(key_id: &str, secret: &str, catalogs: Vec<Catalog>) -> Self {
        Self {
            key_id: key_id.into(),
            secret: secret.into(),
            session_token: None,
            region: "us-east-1".into(),
            catalogs,
            page_size: 50,
            result_page_size: 1000,
            running_polls: 1,
            hostile: None,
        }
    }
}

/// One request the endpoint read.
#[derive(Debug, Clone, Default)]
pub struct Request {
    /// The operation (`ListDatabases`).
    pub operation: String,
    pub body: Value,
    /// The region of the request's credential scope.
    pub region: String,
    pub authorized: bool,
}

/// What the endpoint saw.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub requests: Vec<Request>,
    /// Each StartQueryExecution's `QueryString`.
    pub queries: Vec<String>,
}

impl Seen {
    /// How many requests ran `operation`.
    pub fn count(&self, operation: &str) -> usize {
        self.requests.iter().filter(|r| r.operation == operation).count()
    }
}

/// A started query.
#[derive(Debug, Clone)]
struct Execution {
    columns: Vec<Column>,
    rows: Vec<Vec<Option<String>>>,
    fails: Option<String>,
    polls_left: usize,
}

struct State {
    seen: Seen,
    executions: Vec<Execution>,
}

/// A running endpoint (it stops with the test process).
pub struct FakeServer {
    port: u16,
    state: Arc<Mutex<State>>,
}

impl FakeServer {
    /// `http://127.0.0.1:<port>`: a DSN's `EndpointOverride`.
    pub fn endpoint(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn seen(&self) -> Seen {
        match self.state.lock() {
            Ok(s) => s.seen.clone(),
            Err(p) => p.into_inner().seen.clone(),
        }
    }
}

/// Starts an endpoint answering with `script`.
pub fn start(script: Script) -> std::io::Result<FakeServer> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let state = Arc::new(Mutex::new(State {
        seen: Seen::default(),
        executions: Vec::new(),
    }));
    let s2 = Arc::clone(&state);
    let script = Arc::new(script);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (script, state) = (Arc::clone(&script), Arc::clone(&s2));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(conn, &script, &state);
            });
        }
    });
    Ok(FakeServer { port, state })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn mac(key: &[u8], data: &str) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data.as_bytes())
        .as_ref()
        .to_vec()
}

/// What is wrong with a request's authorization, as AWS's error type, and its scope's region.
fn check(script: &Script, headers: &[(String, String)], body: &[u8]) -> (Option<&'static str>, String) {
    let header = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    let Some(auth) = header("authorization").and_then(|v| v.strip_prefix("AWS4-HMAC-SHA256 ")) else {
        return (Some("MissingAuthenticationTokenException"), String::new());
    };
    let mut credential = "";
    let mut signed = "";
    let mut signature = "";
    for part in auth.split(',').map(str::trim) {
        match part.split_once('=') {
            Some(("Credential", v)) => credential = v,
            Some(("SignedHeaders", v)) => signed = v,
            Some(("Signature", v)) => signature = v,
            _ => return (Some("IncompleteSignatureException"), String::new()),
        }
    }
    let c: Vec<&str> = credential.split('/').collect();
    let [id, date, region, service, "aws4_request"] = c.as_slice() else {
        return (Some("IncompleteSignatureException"), String::new());
    };
    let region = (*region).to_string();
    if *id != script.key_id {
        return (Some("UnrecognizedClientException"), region);
    }
    let signed: Vec<&str> = signed.split(';').collect();
    let date_time = header("x-amz-date").unwrap_or("");
    let token_ok = match &script.session_token {
        Some(t) => {
            header("x-amz-security-token") == Some(t.as_str()) && signed.contains(&"x-amz-security-token")
        }
        None => header("x-amz-security-token").is_none(),
    };
    let must = ["content-type", "host", "x-amz-date", "x-amz-target"];
    if region != script.region
        || *service != "athena"
        || !date_time.starts_with(date)
        || !token_ok
        || !must.iter().all(|m| signed.contains(m))
    {
        return (Some("InvalidSignatureException"), region);
    }
    let mut canonical = String::from("POST\n/\n\n");
    for name in &signed {
        let value = header(name)
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        canonical.push_str(&format!("{name}:{value}\n"));
    }
    canonical.push_str(&format!(
        "\n{}\n{}",
        signed.join(";"),
        hex(digest::digest(&digest::SHA256, body).as_ref())
    ));
    let sts = format!(
        "AWS4-HMAC-SHA256\n{date_time}\n{date}/{region}/athena/aws4_request\n{}",
        hex(digest::digest(&digest::SHA256, canonical.as_bytes()).as_ref())
    );
    let k = mac(format!("AWS4{}", script.secret).as_bytes(), date);
    let k = mac(&k, &region);
    let k = mac(&k, "athena");
    let k = mac(&k, "aws4_request");
    if hex(&mac(&k, &sts)) == signature {
        (None, region)
    } else {
        (Some("InvalidSignatureException"), region)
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
        let length = headers
            .iter()
            .find(|(n, _)| n == "content-length")
            .and_then(|(_, v)| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(1 << 20);
        let mut body = vec![0u8; length];
        r.read_exact(&mut body)?;
        let operation = headers
            .iter()
            .find(|(n, _)| n == "x-amz-target")
            .and_then(|(_, v)| v.strip_prefix("AmazonAthena."))
            .unwrap_or("")
            .to_string();
        let (refused, region) = check(script, &headers, &body);
        let req = Request {
            operation,
            body: serde_json::from_slice(&body).unwrap_or(Value::Null),
            region,
            authorized: refused.is_none(),
        };
        let mut st = match state.lock() {
            Ok(s) => s,
            Err(p) => p.into_inner(),
        };
        st.seen.requests.push(req.clone());
        let (status, answer) = match refused {
            Some(kind) => (
                403,
                json!({"__type": kind, "message": "The request signature we calculated does not match the signature you provided (fake Athena endpoint)."})
                    .to_string(),
            ),
            None => answer(script, &mut st, &req),
        };
        drop(st);
        let h = format!(
            "HTTP/1.1 {status} {}\r\nContent-Type: application/x-amz-json-1.1\r\nContent-Length: {}\r\n\r\n",
            if status < 300 { "OK" } else { "Error" },
            answer.len()
        );
        out.write_all(h.as_bytes())?;
        out.write_all(answer.as_bytes())?;
    }
}

fn error(kind: &str, message: &str) -> (u16, String) {
    (400, json!({"__type": kind, "Message": message}).to_string())
}

/// One page of `items` from the token `token` (an index): the page and the next token.
fn page<T: Clone>(items: &[T], token: Option<&str>, size: usize, same: bool) -> (Vec<T>, Option<String>) {
    let start = token.and_then(|m| m.parse::<usize>().ok()).unwrap_or(0);
    let end = start.saturating_add(size.max(1)).min(items.len());
    let next = (end < items.len()).then(|| end.to_string());
    let next = if same { Some("0".to_string()) } else { next };
    (items.get(start..end).map(<[T]>::to_vec).unwrap_or_default(), next)
}

fn with_next(mut v: Value, next: Option<String>) -> String {
    if let (Some(n), Some(o)) = (next, v.as_object_mut()) {
        o.insert("NextToken".into(), json!(n));
    }
    v.to_string()
}

/// The quoted identifiers of `text` in order (`"a"."b"` gives `a`, `b`).
fn idents(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut name = String::new();
        while let Some(c) = chars.next() {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    name.push('"');
                } else {
                    break;
                }
            } else {
                name.push(c);
            }
        }
        out.push(name);
    }
    out
}

/// The execution of the `SELECT` `sql` (as the connector writes it), or why it cannot run.
fn execute(script: &Script, sql: &str) -> Result<Execution, String> {
    let rest = sql.strip_prefix("SELECT ").ok_or("only SELECT runs here")?;
    let (list, rest) = rest.split_once(" FROM ").ok_or("no FROM")?;
    let from = rest.split(" WHERE ").next().unwrap_or(rest);
    let from = from.split(" ORDER BY ").next().unwrap_or(from);
    let from = from.split(" LIMIT ").next().unwrap_or(from);
    let [c, d, t] = idents(from)
        .try_into()
        .map_err(|_| "FROM names catalog.database.table")?;
    let table = script
        .catalogs
        .iter()
        .find(|(n, _)| *n == c)
        .and_then(|(_, dbs)| dbs.iter().find(|(n, _)| *n == d))
        .and_then(|(_, ts)| ts.iter().find(|x| x.name == t))
        .ok_or_else(|| format!("TABLE_NOT_FOUND: line 1:1: Table '{c}.{d}.{t}' does not exist"))?;
    let picked: Vec<usize> = if list.trim() == "*" {
        (0..table.columns.len()).collect()
    } else {
        idents(list)
            .iter()
            .map(|n| {
                table
                    .columns
                    .iter()
                    .position(|c| c.name == *n)
                    .ok_or_else(|| format!("COLUMN_NOT_FOUND: Column '{n}' cannot be resolved"))
            })
            .collect::<Result<_, _>>()?
    };
    let limit = sql
        .rsplit_once(" LIMIT ")
        .and_then(|(_, n)| n.trim().parse::<usize>().ok())
        .unwrap_or(usize::MAX);
    Ok(Execution {
        columns: picked
            .iter()
            .filter_map(|i| table.columns.get(*i).cloned())
            .collect(),
        rows: table
            .rows
            .iter()
            .take(limit)
            .map(|r| picked.iter().map(|i| r.get(*i).cloned().flatten()).collect())
            .collect(),
        fails: table.fails.clone(),
        polls_left: script.running_polls,
    })
}

/// The answer to an authorized request.
fn answer(script: &Script, st: &mut State, req: &Request) -> (u16, String) {
    let b = &req.body;
    let s = |k: &str| b.get(k).and_then(Value::as_str);
    let same = script.hostile == Some(Hostile::SameToken);
    let size = script.page_size;
    let find_catalog = |n: Option<&str>| script.catalogs.iter().find(|(c, _)| Some(c.as_str()) == n);
    match req.operation.as_str() {
        "ListDataCatalogs" => {
            let names: Vec<&String> = script.catalogs.iter().map(|(n, _)| n).collect();
            let (items, next) = page(&names, s("NextToken"), size, same);
            let list: Vec<Value> = items
                .iter()
                .map(|n| json!({"CatalogName": n, "Type": "GLUE"}))
                .collect();
            (200, with_next(json!({"DataCatalogsSummary": list}), next))
        }
        "ListDatabases" => {
            let Some((_, dbs)) = find_catalog(s("CatalogName")) else {
                return error("MetadataException", "Catalog not found");
            };
            let names: Vec<&String> = dbs.iter().map(|(n, _)| n).collect();
            let (items, next) = page(&names, s("NextToken"), size, same);
            let list: Vec<Value> = items.iter().map(|n| json!({"Name": n})).collect();
            (200, with_next(json!({"DatabaseList": list}), next))
        }
        "ListTableMetadata" => {
            let Some((_, tables)) = find_catalog(s("CatalogName"))
                .and_then(|(_, dbs)| dbs.iter().find(|(n, _)| Some(n.as_str()) == s("DatabaseName")))
            else {
                return error("MetadataException", "Database not found");
            };
            let (items, next) = page(tables, s("NextToken"), size, same);
            let list: Vec<Value> = items
                .iter()
                .map(|t| {
                    let cols: Vec<Value> = t.columns.iter().map(|c| json!({"Name": c.name, "Type": c.hive})).collect();
                    json!({"Name": t.name, "TableType": if t.view { "VIRTUAL_VIEW" } else { "EXTERNAL_TABLE" },
                           "Columns": cols})
                })
                .collect();
            (200, with_next(json!({"TableMetadataList": list}), next))
        }
        "StartQueryExecution" => {
            let Some(sql) = s("QueryString") else {
                return error("InvalidRequestException", "QueryString is required");
            };
            if s("ClientRequestToken").is_none_or(|t| t.len() < 32) {
                return error("InvalidRequestException", "ClientRequestToken is required");
            }
            st.seen.queries.push(sql.to_string());
            match execute(script, sql) {
                Ok(e) => {
                    st.executions.push(e);
                    (
                        200,
                        json!({"QueryExecutionId": format!("q{}", st.executions.len())}).to_string(),
                    )
                }
                Err(m) => error("InvalidRequestException", &m),
            }
        }
        "GetQueryExecution" | "GetQueryResults" | "StopQueryExecution" => {
            let index = s("QueryExecutionId")
                .and_then(|id| id.strip_prefix('q'))
                .and_then(|n| n.parse::<usize>().ok())
                .and_then(|n| n.checked_sub(1));
            let Some(e) = index.and_then(|i| st.executions.get_mut(i)) else {
                return error("InvalidRequestException", "QueryExecution was not found");
            };
            match req.operation.as_str() {
                "StopQueryExecution" => (200, "{}".into()),
                "GetQueryExecution" => {
                    let status = if let Some(reason) = &e.fails {
                        json!({"State": "FAILED", "StateChangeReason": reason,
                               "AthenaError": {"ErrorCategory": 2, "ErrorType": 1301, "ErrorMessage": reason}})
                    } else if e.polls_left > 0 || script.hostile == Some(Hostile::NeverDone) {
                        e.polls_left = e.polls_left.saturating_sub(1);
                        json!({"State": "RUNNING"})
                    } else {
                        json!({"State": "SUCCEEDED"})
                    };
                    (
                        200,
                        json!({"QueryExecution": {"QueryExecutionId": s("QueryExecutionId"), "Status": status}})
                            .to_string(),
                    )
                }
                _ => {
                    if script.hostile == Some(Hostile::Garbage) {
                        return (200, "\u{0}\u{1} not JSON".into());
                    }
                    let mut all: Vec<Vec<Option<String>>> =
                        vec![e.columns.iter().map(|c| Some(c.name.clone())).collect()];
                    all.extend(e.rows.iter().cloned());
                    let (items, next) = page(&all, s("NextToken"), script.result_page_size, same);
                    let rows: Vec<Value> = items
                        .iter()
                        .map(|r| {
                            let data: Vec<Value> = r
                                .iter()
                                .map(|v| match v {
                                    Some(t) => json!({"VarCharValue": t}),
                                    None => json!({}),
                                })
                                .collect();
                            json!({"Data": data})
                        })
                        .collect();
                    let info: Vec<Value> = e
                        .columns
                        .iter()
                        .map(|c| json!({"Name": c.name, "Label": c.name, "Type": c.result, "Nullable": "UNKNOWN"}))
                        .collect();
                    (
                        200,
                        with_next(
                            json!({"ResultSet": {"Rows": rows, "ResultSetMetadata": {"ColumnInfo": info}},
                                   "UpdateCount": 0}),
                            next,
                        ),
                    )
                }
            }
        }
        other => error("UnknownOperationException", &format!("unknown operation {other}")),
    }
}
