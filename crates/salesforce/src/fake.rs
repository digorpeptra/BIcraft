//! A scripted Salesforce REST server on 127.0.0.1 for tests (feature `fake-server`): it serves
//! the resources the connector calls as Salesforce's public developer documentation describes
//! them: the OAuth userinfo endpoint (`/services/oauth2/userinfo`, naming this server as the
//! instance), the global describe, an object's describe, SOQL queries of the simple form the
//! connector writes (`SELECT f, … FROM Object [ORDER BY f] [LIMIT n]`, paged by
//! `nextRecordsUrl` and `Sforce-Query-Options: batchSize`), the `Report` object, and a report's
//! describe and synchronous run. It refuses a request without the script's bearer token with
//! HTTP 401 `INVALID_SESSION_ID`. It is also the org's OAuth 2.0 server for the web server flow:
//! `/services/oauth2/authorize` redirects to the `redirect_uri` with a code when the client id
//! is the script's, and `/services/oauth2/token` trades that code (recording its PKCE challenge
//! and verifier) or the refresh token for the script's access token, answering as Salesforce
//! does (`instance_url`, no `expires_in`). Written for these tests; no Salesforce service is
//! involved.
//!
//! Role: serve connector (test)

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};

/// An sObject of the fake: its fields `(name, type)` and its records (objects by field name).
#[derive(Debug, Clone)]
pub struct Object {
    pub name: String,
    pub queryable: bool,
    pub fields: Vec<(String, String)>,
    pub records: Vec<Value>,
}

impl Object {
    pub fn new(name: &str, fields: &[(&str, &str)], records: Vec<Value>) -> Self {
        Self {
            name: name.into(),
            queryable: true,
            fields: fields
                .iter()
                .map(|(n, t)| (n.to_string(), t.to_string()))
                .collect(),
            records,
        }
    }
}

/// A report of the fake: its detail columns `(key, label, dataType)` and its rows, each cell's
/// `value` as the Analytics REST API writes it.
#[derive(Debug, Clone)]
pub struct Report {
    pub id: String,
    pub name: String,
    /// `TABULAR`, `SUMMARY` or `MATRIX`.
    pub format: String,
    pub columns: Vec<(String, String, String)>,
    pub rows: Vec<Vec<Value>>,
    /// Whether the run returned every row (`allData`).
    pub all_data: bool,
}

impl Report {
    pub fn new(id: &str, name: &str, columns: &[(&str, &str, &str)], rows: Vec<Vec<Value>>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            format: "TABULAR".into(),
            columns: columns
                .iter()
                .map(|(k, l, t)| (k.to_string(), l.to_string(), t.to_string()))
                .collect(),
            rows,
            all_data: true,
        }
    }
}

/// The server's token, its org and how it pages.
#[derive(Debug, Clone)]
pub struct Script {
    pub token: String,
    /// The connected app's consumer key the authorization endpoint accepts.
    pub client_id: String,
    pub objects: Vec<Object>,
    pub reports: Vec<Report>,
    /// Most records on one page, whatever `batchSize` asks.
    pub page_records: usize,
    /// Every query page names a next one, forever.
    pub endless: bool,
    /// The `urls.rest` the userinfo answer gives instead of this server's.
    pub instance: Option<String>,
    /// Each answer is sent a byte at a time, this far apart.
    pub drip: Option<Duration>,
}

impl Script {
    pub fn new(token: &str, objects: Vec<Object>, reports: Vec<Report>) -> Self {
        Self {
            token: token.into(),
            client_id: CLIENT_ID.into(),
            objects,
            reports,
            page_records: 2000,
            endless: false,
            instance: None,
            drip: None,
        }
    }
}

/// The consumer key a script accepts by default.
pub const CLIENT_ID: &str = "fake-consumer-key";
/// The refresh token the token endpoint issues.
pub const REFRESH_TOKEN: &str = "fake-salesforce-refresh-token";
/// The account the ID token and userinfo name.
pub const ACCOUNT: &str = "analyst@example.com";

/// What the server saw.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// Each request's method and target (path and query string).
    pub requests: Vec<(String, String)>,
    /// Whether each request carried the right bearer token.
    pub signed: Vec<bool>,
    /// Each SOQL statement that passed the sign-in.
    pub soql: Vec<String>,
    /// Each request's `Sforce-Query-Options` header.
    pub query_options: Vec<String>,
    /// The `scope` of each authorization request.
    pub scopes: Vec<String>,
    /// The `grant_type` of each token request that succeeded.
    pub grants: Vec<String>,
    /// The PKCE `(code_challenge, code_verifier)` of each code traded.
    pub pkce: Vec<(String, String)>,
}

struct State {
    seen: Seen,
    /// Query cursors: their records, already projected.
    cursors: HashMap<String, Vec<Value>>,
    /// Authorization codes issued: their PKCE challenge.
    codes: HashMap<String, String>,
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

    /// The login URL clients use: `http://127.0.0.1:<port>`.
    pub fn login_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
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
        cursors: HashMap::new(),
        codes: HashMap::new(),
        next: 0,
    }));
    let s2 = Arc::clone(&state);
    let script = Arc::new(script);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (script, state) = (Arc::clone(&script), Arc::clone(&s2));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(conn, port, &script, &state);
            });
        }
    });
    Ok(FakeServer { port, state })
}

/// A percent-encoded text decoded (`+` is a space).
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
        out.push(if c == b'+' { b' ' } else { c });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn ok(v: Value) -> (u16, Vec<u8>) {
    (200, v.to_string().into_bytes())
}

fn error(status: u16, code: &str, message: &str) -> (u16, Vec<u8>) {
    (
        status,
        json!([{"message": message, "errorCode": code}])
            .to_string()
            .into_bytes(),
    )
}

/// Serves the requests of one connection.
fn serve(conn: TcpStream, port: u16, script: &Script, state: &Mutex<State>) -> std::io::Result<()> {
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
        let signed = header("authorization") == format!("Bearer {}", script.token);
        let batch = header("sforce-query-options")
            .strip_prefix("batchSize=")
            .and_then(|b| b.parse::<usize>().ok())
            .unwrap_or(2000);
        {
            let mut s = lock(state);
            s.seen.requests.push((method.clone(), target.clone()));
            s.seen.signed.push(signed);
            s.seen.query_options.push(header("sforce-query-options"));
        }
        let reply = if target.starts_with("/services/oauth2/authorize")
            || target.starts_with("/services/oauth2/token")
        {
            oauth(&method, &target, &body, port, script, state)
        } else if signed {
            route(&method, &target, port, batch, script, state)
        } else {
            error(401, "INVALID_SESSION_ID", "Session expired or invalid")
        };
        if !send(&mut out, &reply, script.drip)? || header("connection").eq_ignore_ascii_case("close") {
            return Ok(());
        }
    }
}

/// The `key=value` pairs of a query string or form, decoded.
fn pairs(text: &str) -> HashMap<String, String> {
    text.split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (decode(k), decode(v)))
        .collect()
}

/// A text as a query component.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The OAuth 2.0 endpoints of the web server flow.
fn oauth(
    method: &str,
    target: &str,
    body: &[u8],
    port: u16,
    script: &Script,
    state: &Mutex<State>,
) -> (u16, Vec<u8>) {
    let oauth_error = |code: &str, what: &str| {
        (
            400,
            json!({"error": code, "error_description": what})
                .to_string()
                .into_bytes(),
        )
    };
    match (method, target.split_once('?')) {
        ("GET", Some(("/services/oauth2/authorize", query))) => {
            let q = pairs(query);
            let get = |k: &str| q.get(k).cloned().unwrap_or_default();
            if get("client_id") != script.client_id {
                return oauth_error("invalid_client_id", "client identifier invalid");
            }
            if get("response_type") != "code" || get("code_challenge_method") != "S256" {
                return oauth_error(
                    "unsupported_response_type",
                    "the fake runs the code flow with PKCE only",
                );
            }
            let code = {
                let mut s = lock(state);
                s.seen.scopes.push(get("scope"));
                s.next += 1;
                let code = format!("fake-code-{}", s.next);
                s.codes.insert(code.clone(), get("code_challenge"));
                code
            };
            let location = format!(
                "{}?code={}&state={}",
                get("redirect_uri"),
                encode(&code),
                encode(&get("state"))
            );
            (302, format!("Location: {location}").into_bytes())
        }
        ("POST", None) if target == "/services/oauth2/token" => {
            let f = pairs(&String::from_utf8_lossy(body));
            let get = |k: &str| f.get(k).cloned().unwrap_or_default();
            let grant = get("grant_type");
            let ok_grant = match grant.as_str() {
                "authorization_code" => {
                    let mut s = lock(state);
                    match s.codes.remove(&get("code")) {
                        Some(challenge) => {
                            s.seen.pkce.push((challenge, get("code_verifier")));
                            true
                        }
                        None => false,
                    }
                }
                "refresh_token" => get("refresh_token") == REFRESH_TOKEN,
                _ => false,
            };
            if !ok_grant || get("client_id") != script.client_id {
                return oauth_error("invalid_grant", "authentication failure");
            }
            lock(state).seen.grants.push(grant);
            ok(json!({
                "access_token": script.token,
                "refresh_token": REFRESH_TOKEN,
                "instance_url": format!("http://127.0.0.1:{port}"),
                "id": format!("http://127.0.0.1:{port}/id/00Dfake/005fake"),
                "token_type": "Bearer",
                "issued_at": "1765000000000",
                "scope": "api openid profile refresh_token",
                // {"preferred_username":"analyst@example.com"}
                "id_token": "e30.eyJwcmVmZXJyZWRfdXNlcm5hbWUiOiJhbmFseXN0QGV4YW1wbGUuY29tIn0.c2ln",
            }))
        }
        _ => oauth_error(
            "invalid_request",
            "the fake answers GET authorize and POST token only",
        ),
    }
}

/// The answer to one signed request.
fn route(
    method: &str,
    target: &str,
    port: u16,
    batch: usize,
    script: &Script,
    state: &Mutex<State>,
) -> (u16, Vec<u8>) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let params: HashMap<String, String> = query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), decode(v)))
        .collect();
    if method != "GET" {
        return error(405, "METHOD_NOT_ALLOWED", "the fake answers GET only");
    }
    if path == "/services/oauth2/userinfo" {
        let rest = script
            .instance
            .clone()
            .unwrap_or_else(|| format!("http://127.0.0.1:{port}/services/data/v{{version}}/"));
        return ok(json!({
            "preferred_username": ACCOUNT,
            "urls": {"rest": rest, "sobjects": rest.replace("/services/data/v{version}/", "/services/data/v{version}/sobjects/")},
        }));
    }
    let Some(rest) = path.strip_prefix("/services/data/v") else {
        return error(404, "NOT_FOUND", "The requested resource does not exist");
    };
    let (version, rest) = rest.split_once('/').unwrap_or((rest, ""));
    let segs: Vec<String> = rest.split('/').filter(|s| !s.is_empty()).map(decode).collect();
    let segs: Vec<&str> = segs.iter().map(String::as_str).collect();
    match segs.as_slice() {
        ["sobjects"] => ok(json!({
            "encoding": "UTF-8",
            "maxBatchSize": 200,
            "sobjects": script.objects.iter().map(|o| json!({
                "name": o.name, "label": o.name, "custom": o.name.ends_with("__c"),
                "queryable": o.queryable,
            })).collect::<Vec<_>>(),
        })),
        ["sobjects", name, "describe"] => match script.objects.iter().find(|o| o.name == *name) {
            Some(o) => ok(json!({
                "name": o.name,
                "fields": o.fields.iter().map(|(n, t)| json!({"name": n, "label": n, "type": t})).collect::<Vec<_>>(),
            })),
            None => error(404, "NOT_FOUND", "The requested resource does not exist"),
        },
        ["query"] => {
            let soql = params.get("q").cloned().unwrap_or_default();
            lock(state).seen.soql.push(soql.clone());
            match run(&soql, script) {
                Ok(records) => {
                    let id = {
                        let mut s = lock(state);
                        s.next += 1;
                        let id = format!("01gFAKE{}", s.next);
                        s.cursors.insert(id.clone(), records);
                        id
                    };
                    page(version, &id, 0, batch, script, state)
                }
                Err(e) => e,
            }
        }
        ["query", cursor] => {
            let Some((id, from)) = cursor.rsplit_once('-') else {
                return error(400, "INVALID_QUERY_LOCATOR", "invalid query locator");
            };
            let from = from.parse::<usize>().unwrap_or(0);
            page(version, id, from, batch, script, state)
        }
        ["analytics", "reports", id, rest @ ..] => {
            let Some(r) = script.reports.iter().find(|r| r.id == *id) else {
                return error(404, "NOT_FOUND", "The report does not exist");
            };
            let mut columns = Map::new();
            for (k, l, t) in &r.columns {
                columns.insert(k.clone(), json!({"label": l, "dataType": t}));
            }
            let mut v = json!({
                "reportMetadata": {
                    "id": r.id, "name": r.name, "reportFormat": r.format,
                    "detailColumns": r.columns.iter().map(|(k, _, _)| k.clone()).collect::<Vec<_>>(),
                },
                "reportExtendedMetadata": {"detailColumnInfo": columns},
            });
            match rest {
                ["describe"] => ok(v),
                [] if params.get("includeDetails").map(String::as_str) == Some("true") => {
                    let rows: Vec<Value> = r
                        .rows
                        .iter()
                        .map(|row| {
                            json!({"dataCells": row.iter().map(|c| {
                                let label = match c { Value::Null => "-".to_string(), Value::String(s) => s.clone(), o => o.to_string() };
                                json!({"label": label, "value": c})
                            }).collect::<Vec<_>>()})
                        })
                        .collect();
                    v["allData"] = json!(r.all_data);
                    v["hasDetailRows"] = json!(true);
                    v["factMap"] = json!({"T!T": {"aggregates": [{"label": r.rows.len().to_string(), "value": r.rows.len()}], "rows": rows}});
                    ok(v)
                }
                _ => error(404, "NOT_FOUND", "The requested resource does not exist"),
            }
        }
        _ => error(404, "NOT_FOUND", "The requested resource does not exist"),
    }
}

/// The records a `SELECT f, … FROM Object [ORDER BY f] [LIMIT n]` statement returns, each with
/// its `attributes` and the selected fields, or the API's error.
fn run(soql: &str, script: &Script) -> Result<Vec<Value>, (u16, Vec<u8>)> {
    let malformed = || {
        error(
            400,
            "MALFORMED_QUERY",
            "the fake runs SELECT … FROM … [ORDER BY …] [LIMIT …] only",
        )
    };
    let rest = soql.strip_prefix("SELECT ").ok_or_else(malformed)?;
    let (list, rest) = rest.split_once(" FROM ").ok_or_else(malformed)?;
    let mut words = rest.split_whitespace();
    let object = words.next().ok_or_else(malformed)?;
    let mut order = None;
    let mut limit = None;
    while let Some(w) = words.next() {
        match w {
            "ORDER" if words.next() == Some("BY") => order = words.next().map(str::to_string),
            "LIMIT" => limit = words.next().and_then(|n| n.parse::<usize>().ok()),
            _ => return Err(malformed()),
        }
    }
    let fields: Vec<&str> = list.split(',').map(str::trim).collect();
    // the Report object lists the script's reports
    let (known, mut records): (Vec<String>, Vec<Value>) = if object == "Report" {
        (
            vec!["Id".into(), "Name".into()],
            script
                .reports
                .iter()
                .map(|r| json!({"Id": r.id, "Name": r.name}))
                .collect(),
        )
    } else {
        let o = script.objects.iter().find(|o| o.name == object).ok_or_else(|| {
            error(
                400,
                "INVALID_TYPE",
                &format!("sObject type '{object}' is not supported."),
            )
        })?;
        (
            o.fields.iter().map(|(n, _)| n.clone()).collect(),
            o.records.clone(),
        )
    };
    for f in &fields {
        if !known.iter().any(|k| k == f) {
            return Err(error(
                400,
                "INVALID_FIELD",
                &format!("No such column '{f}' on entity '{object}'."),
            ));
        }
    }
    if let Some(o) = order {
        records.sort_by(|a, b| {
            let k = |r: &Value| r.get(&o).and_then(Value::as_str).unwrap_or("").to_string();
            k(a).cmp(&k(b))
        });
    }
    if let Some(n) = limit {
        records.truncate(n);
    }
    Ok(records
        .iter()
        .map(|r| {
            let mut out = Map::new();
            out.insert(
                "attributes".into(),
                json!({"type": object, "url": format!("/services/data/v58.0/sobjects/{object}/x")}),
            );
            for f in &fields {
                out.insert(f.to_string(), r.get(*f).cloned().unwrap_or(Value::Null));
            }
            Value::Object(out)
        })
        .collect())
}

/// A page of cursor `id` from record `from`.
fn page(
    version: &str,
    id: &str,
    from: usize,
    batch: usize,
    script: &Script,
    state: &Mutex<State>,
) -> (u16, Vec<u8>) {
    let Some(records) = lock(state).cursors.get(id).cloned() else {
        return error(400, "INVALID_QUERY_LOCATOR", "invalid query locator");
    };
    let size = batch.min(script.page_records).max(1);
    let to = from.saturating_add(size).min(records.len());
    let page: Vec<Value> = records.get(from..to).unwrap_or_default().to_vec();
    let more = to < records.len() || script.endless;
    let mut v = json!({"totalSize": records.len(), "done": !more, "records": page});
    if more {
        v["nextRecordsUrl"] = json!(format!(
            "/services/data/v{version}/query/{id}-{}",
            to.max(from + 1)
        ));
    }
    ok(v)
}

/// Writes `reply`; false when the connection is to be closed after it.
fn send(out: &mut TcpStream, reply: &(u16, Vec<u8>), drip: Option<Duration>) -> std::io::Result<bool> {
    let (status, body) = reply;
    if *status == 302 {
        // a redirect: `body` is its `Location` header
        let head = format!(
            "HTTP/1.1 302 Found\r\n{}\r\nContent-Length: 0\r\n\r\n",
            String::from_utf8_lossy(body)
        );
        out.write_all(head.as_bytes())?;
        return Ok(true);
    }
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json;charset=UTF-8\r\nContent-Length: {}\r\n\r\n",
        if *status == 200 { "OK" } else { "Error" },
        body.len()
    );
    out.write_all(head.as_bytes())?;
    match drip {
        None => out.write_all(body)?,
        Some(gap) => {
            for b in body {
                std::thread::sleep(gap);
                if out.write_all(std::slice::from_ref(b)).is_err() {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}
