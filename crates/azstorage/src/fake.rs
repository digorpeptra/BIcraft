//! A scripted Azure Storage server on 127.0.0.1 for tests (feature `fake-server`), addressed in
//! path style (`http://127.0.0.1:<port>/<account>`, as the storage emulator is): it answers the
//! Blob service's *List Containers*, *List Blobs* and *Get Blob*, the Data Lake service's
//! *Path - List* (`resource=filesystem`, with `creationTime` as a Windows file time) and file
//! reads, and the Table service's *Query Tables* and *Query Entities* (JSON, minimal metadata,
//! continued by `x-ms-continuation-NextTableName` / `-NextPartitionKey` / `-NextRowKey`), from
//! an in-memory account, in pages of the script's size. It checks each request's authorization
//! as the service does: a Shared Key signature recomputed here from the request it received (its
//! own canonicalization, the Table service's string for a Table request, so a bug of the
//! client's signer is not repeated), a bearer token, the script's shared access signature
//! (each of its parameters in the query string as given, no `Authorization` header), or none
//! when the script allows anonymous reads; it answers HTTP 403 `AuthenticationFailed` otherwise. Hostile modes send a
//! listing that never ends, a blob whose announced length is huge, a marker that never changes,
//! a body that is not XML, or an error that echoes the request's credential. Written for these
//! tests from Microsoft Learn's REST API pages; no real account is involved.
//!
//! Role: serve connector (test)

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use serde_json::json;

/// A blob of the fake account; `/` in its name makes the Data Lake folders.
#[derive(Debug, Clone)]
pub struct Blob {
    pub name: String,
    pub bytes: Vec<u8>,
    pub content_type: String,
}

impl Blob {
    pub fn new(name: &str, bytes: &[u8], content_type: &str) -> Self {
        Self {
            name: name.into(),
            bytes: bytes.to_vec(),
            content_type: content_type.into(),
        }
    }
}

/// A misbehaving answer, for the bounds of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hostile {
    /// Listings stream forever (no `Content-Length`, the XML or JSON never closes).
    Endless,
    /// Blob reads announce a `Content-Length` of 1 TiB, then send a few bytes.
    HugeLength,
    /// Listings always say there is a next page, with the same marker or continuation.
    SameMarker,
    /// Listings are not XML or JSON.
    Garbage,
    /// Every request is answered HTTP 400 with its `Authorization` header in the message.
    EchoAuth,
}

/// The server's account and how it answers.
#[derive(Debug, Clone)]
pub struct Script {
    pub account: String,
    /// The account key, base64.
    pub key: String,
    /// The bearer token accepted.
    pub token: String,
    /// Anonymous requests are answered.
    pub public: bool,
    /// The shared access signature accepted (`sv=…&sig=…`); `None`: none is.
    pub sas: Option<String>,
    pub containers: Vec<(String, Vec<Blob>)>,
    /// The Table service's tables: each a name and its entities as the service writes them in
    /// JSON (annotations included), with `PartitionKey` and `RowKey`.
    pub tables: Vec<(String, Vec<serde_json::Value>)>,
    /// Items per listing page.
    pub page_size: usize,
    pub hostile: Option<Hostile>,
}

impl Script {
    pub fn new(account: &str, key: &str, token: &str, containers: Vec<(String, Vec<Blob>)>) -> Self {
        Self {
            account: account.into(),
            key: key.into(),
            token: token.into(),
            public: false,
            sas: None,
            containers,
            tables: Vec::new(),
            page_size: 5000,
            hostile: None,
        }
    }
}

/// One request the server read.
#[derive(Debug, Clone, Default)]
pub struct Request {
    /// The path after the account, decoded (`/raw/a.csv`).
    pub path: String,
    /// The query parameters, decoded, in order.
    pub query: Vec<(String, String)>,
    /// `key`, `token`, `sas` or `anonymous`: what the request carried.
    pub auth: String,
    pub authorized: bool,
    /// A Table service request (it sent `DataServiceVersion`).
    pub table: bool,
}

/// What the server saw.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub requests: Vec<Request>,
}

/// A running server (it stops with the test process).
pub struct FakeServer {
    port: u16,
    account: String,
    seen: Arc<Mutex<Seen>>,
}

impl FakeServer {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The Blob account argument that reaches it (`http://127.0.0.1:port/<account>`).
    pub fn account_url(&self) -> String {
        format!("http://127.0.0.1:{}/{}", self.port, self.account)
    }

    pub fn seen(&self) -> Seen {
        match self.seen.lock() {
            Ok(s) => s.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }
}

/// Starts a server answering with `script`.
pub fn start(script: Script) -> std::io::Result<FakeServer> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s2 = Arc::clone(&seen);
    let account = script.account.clone();
    let script = Arc::new(script);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (script, seen) = (Arc::clone(&script), Arc::clone(&s2));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(conn, &script, &seen);
            });
        }
    });
    Ok(FakeServer { port, account, seen })
}

fn decode(t: &str) -> String {
    crate::decode_segment(t)
}

/// The Shared Key string to sign of a GET as Learn lays it out, from what was received.
fn expected_string(account: &str, raw_path: &str, raw_query: &str, headers: &[(String, String)]) -> String {
    let mut ms: Vec<String> = headers
        .iter()
        .filter(|(n, _)| n.starts_with("x-ms-"))
        .map(|(n, v)| format!("{n}:{}", v.trim()))
        .collect();
    ms.sort();
    let mut params: Vec<(String, String)> = raw_query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (n, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(n).to_ascii_lowercase(), decode(v))
        })
        .collect();
    params.sort();
    let mut resource = format!("/{account}{raw_path}");
    for (n, v) in params {
        resource.push_str(&format!("\n{n}:{v}"));
    }
    let mut s = String::from("GET\n\n\n\n\n\n\n\n\n\n\n\n");
    for h in ms {
        s.push_str(&h);
        s.push('\n');
    }
    s.push_str(&resource);
    s
}

/// The Table service's Shared Key string to sign of a GET, from what was received: the verb, empty
/// `Content-MD5` and `Content-Type`, the date (`x-ms-date`, else `Date`), the resource and only
/// its `comp` parameter.
fn expected_table_string(
    account: &str,
    raw_path: &str,
    raw_query: &str,
    headers: &[(String, String)],
) -> String {
    let header = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    let date = header("x-ms-date").or_else(|| header("date")).unwrap_or("");
    let comp = raw_query
        .split('&')
        .find_map(|p| p.strip_prefix("comp="))
        .map(|c| format!("?comp={}", decode(c)))
        .unwrap_or_default();
    format!("GET\n\n\n{date}\n/{account}{raw_path}{comp}")
}

fn authorized(
    script: &Script,
    raw_path: &str,
    raw_query: &str,
    headers: &[(String, String)],
) -> (String, bool) {
    let auth = headers
        .iter()
        .find(|(n, _)| n == "authorization")
        .map(|(_, v)| v.clone());
    let params: Vec<&str> = raw_query.split('&').filter(|p| !p.is_empty()).collect();
    if params.iter().any(|p| p.starts_with("sig=")) {
        // a shared access signature: its parameters exactly as issued, and nothing else to authorize
        let ok = auth.is_none()
            && script.sas.as_deref().is_some_and(|want| {
                want.trim_start_matches('?')
                    .split('&')
                    .filter(|p| !p.is_empty())
                    .all(|w| params.contains(&w))
            });
        return ("sas".into(), ok);
    }
    let Some(auth) = auth else {
        return ("anonymous".into(), script.public);
    };
    if let Some(t) = auth.strip_prefix("Bearer ") {
        return ("token".into(), t == script.token);
    }
    let Some((acct, sig)) = auth.strip_prefix("SharedKey ").and_then(|r| r.split_once(':')) else {
        return ("unknown".into(), false);
    };
    let Ok(key) = base64::engine::general_purpose::STANDARD.decode(&script.key) else {
        return ("key".into(), false);
    };
    let table = headers.iter().any(|(n, _)| n == "dataserviceversion");
    let sts = if table {
        expected_table_string(&script.account, raw_path, raw_query, headers)
    } else {
        expected_string(&script.account, raw_path, raw_query, headers)
    };
    let k = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, &key);
    let want =
        base64::engine::general_purpose::STANDARD.encode(aws_lc_rs::hmac::sign(&k, sts.as_bytes()).as_ref());
    ("key".into(), acct == script.account && sig == want)
}

/// Serves the requests of one connection.
fn serve(conn: TcpStream, script: &Script, seen: &Mutex<Seen>) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut out = conn.try_clone()?;
    let mut r = BufReader::new(conn);
    loop {
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 {
            return Ok(());
        }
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
        let (raw_path, raw_query) = target.split_once('?').unwrap_or((target.as_str(), ""));
        let (auth, ok) = authorized(script, raw_path, raw_query, &headers);
        let prefix = format!("/{}", script.account);
        let path = decode(raw_path.strip_prefix(&prefix).unwrap_or(raw_path));
        let query: Vec<(String, String)> = raw_query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (n, v) = p.split_once('=').unwrap_or((p, ""));
                (decode(n), decode(v))
            })
            .collect();
        let table = headers.iter().any(|(n, _)| n == "dataserviceversion");
        let req = Request {
            path,
            query,
            auth,
            authorized: ok,
            table,
        };
        match seen.lock() {
            Ok(mut s) => s.requests.push(req.clone()),
            Err(p) => p.into_inner().requests.push(req.clone()),
        }
        let keep = if script.hostile == Some(Hostile::EchoAuth) {
            let echoed = headers
                .iter()
                .find(|(n, _)| n == "authorization")
                .map_or("", |(_, v)| v.as_str());
            let body = format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><Error><Code>InvalidHeaderValue</Code>\
                 <Message>Unexpected authorization {}</Message></Error>",
                xml_escape(echoed)
            );
            send(&mut out, 400, "application/xml", body.as_bytes(), &[])?
        } else if ok && table {
            table_answer(&mut out, script, &req)?
        } else if ok {
            answer(&mut out, script, &req)?
        } else if table {
            let body = r#"{"odata.error":{"code":"AuthenticationFailed","message":{"lang":"en-US","value":"Server failed to authenticate the request."}}}"#;
            send(
                &mut out,
                403,
                "application/json",
                body.as_bytes(),
                &[("x-ms-error-code", "AuthenticationFailed".into())],
            )?
        } else {
            let body = "<?xml version=\"1.0\" encoding=\"utf-8\"?><Error><Code>AuthenticationFailed</Code>\
                        <Message>Server failed to authenticate the request.</Message></Error>";
            send(&mut out, 403, "application/xml", body.as_bytes(), &[])?
        };
        if !keep {
            return Ok(());
        }
    }
}

fn send(
    out: &mut TcpStream,
    status: u16,
    ctype: &str,
    body: &[u8],
    extra: &[(&str, String)],
) -> std::io::Result<bool> {
    let mut h = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n",
        if status < 300 { "OK" } else { "Error" },
        body.len()
    );
    for (n, v) in extra {
        h.push_str(&format!("{n}: {v}\r\n"));
    }
    if status >= 400
        && let Some(code) = std::str::from_utf8(body)
            .ok()
            .and_then(|b| b.split("<Code>").nth(1))
            .and_then(|b| b.split('<').next())
    {
        h.push_str(&format!("x-ms-error-code: {code}\r\n"));
    }
    h.push_str("\r\n");
    out.write_all(h.as_bytes())?;
    out.write_all(body)?;
    Ok(true)
}

fn not_found(out: &mut TcpStream, code: &str) -> std::io::Result<bool> {
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><Error><Code>{code}</Code><Message>The specified resource does not exist.</Message></Error>"
    );
    send(out, 404, "application/xml", body.as_bytes(), &[])
}

fn xml_escape(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

const MODIFIED: &str = "Mon, 14 Dec 2026 09:30:05 GMT";
const CREATED: &str = "Sun, 13 Dec 2026 08:00:00 GMT";
/// [`CREATED`] as a Windows file time (100-nanosecond intervals since 1601-01-01 UTC).
const CREATED_FILE_TIME: &str = "134416224000000000";

/// One page of `items` from the marker `marker` (an index): the page and the next marker.
fn page<T: Clone>(items: &[T], marker: Option<&str>, size: usize) -> (Vec<T>, Option<String>) {
    let start = marker.and_then(|m| m.parse::<usize>().ok()).unwrap_or(0);
    let size = size.max(1);
    let end = start.saturating_add(size).min(items.len());
    let next = (end < items.len()).then(|| end.to_string());
    (items.get(start..end).map(<[T]>::to_vec).unwrap_or_default(), next)
}

/// The answer to an authorized request; false when the connection is to be closed.
fn answer(out: &mut TcpStream, script: &Script, req: &Request) -> std::io::Result<bool> {
    let q = |n: &str| req.query.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    let parts: Vec<&str> = req.path.split('/').filter(|s| !s.is_empty()).collect();
    let listing = q("comp") == Some("list") || q("resource") == Some("filesystem");
    if listing {
        match script.hostile {
            Some(Hostile::Endless) => {
                out.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nConnection: close\r\n\r\n",
                )?;
                out.write_all(b"<EnumerationResults><Blobs>")?;
                let block = "<Blob><Name>x</Name></Blob>".repeat(256);
                while out.write_all(block.as_bytes()).is_ok() {}
                return Ok(false);
            }
            Some(Hostile::Garbage) => {
                return send(out, 200, "application/xml", b"\x00\x01 not a listing", &[]);
            }
            _ => {}
        }
    }
    let same = script.hostile == Some(Hostile::SameMarker);
    match (parts.as_slice(), q("comp"), q("resource")) {
        ([], Some("list"), _) => {
            let names: Vec<String> = script.containers.iter().map(|(n, _)| n.clone()).collect();
            let (items, next) = page(&names, q("marker"), script.page_size);
            let next = if same { Some("m".to_string()) } else { next };
            let mut x = String::from(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><EnumerationResults ServiceEndpoint=\"http://127.0.0.1/\"><Containers>",
            );
            for n in items {
                x.push_str(&format!(
                    "<Container><Name>{}</Name><Properties><Last-Modified>{MODIFIED}</Last-Modified></Properties></Container>",
                    xml_escape(&n)
                ));
            }
            x.push_str(&format!(
                "</Containers><NextMarker>{}</NextMarker></EnumerationResults>",
                next.unwrap_or_default()
            ));
            send(out, 200, "application/xml", x.as_bytes(), &[])
        }
        ([c], Some("list"), _) => {
            let Some((_, blobs)) = script.containers.iter().find(|(n, _)| n == c) else {
                return not_found(out, "ContainerNotFound");
            };
            let (items, next) = page(blobs, q("marker"), script.page_size);
            let next = if same { Some("m".to_string()) } else { next };
            let mut x = format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?><EnumerationResults ServiceEndpoint=\"http://127.0.0.1/\" ContainerName=\"{}\"><Blobs>",
                xml_escape(c)
            );
            for b in items {
                x.push_str(&format!(
                    "<Blob><Name>{}</Name><Properties><Creation-Time>{CREATED}</Creation-Time><Last-Modified>{MODIFIED}</Last-Modified>\
                     <Content-Length>{}</Content-Length><Content-Type>{}</Content-Type><BlobType>BlockBlob</BlobType></Properties></Blob>",
                    xml_escape(&b.name),
                    b.bytes.len(),
                    xml_escape(&b.content_type)
                ));
            }
            x.push_str(&format!(
                "</Blobs><NextMarker>{}</NextMarker></EnumerationResults>",
                next.unwrap_or_default()
            ));
            send(out, 200, "application/xml", x.as_bytes(), &[])
        }
        ([fs], _, Some("filesystem")) => {
            let Some((_, blobs)) = script.containers.iter().find(|(n, _)| n == fs) else {
                return send(
                    out,
                    404,
                    "application/json",
                    br#"{"error":{"code":"FilesystemNotFound","message":"The specified filesystem does not exist."}}"#,
                    &[],
                );
            };
            let recursive = q("recursive") == Some("true");
            let dir = q("directory").unwrap_or("").trim_matches('/');
            let under = |name: &str| dir.is_empty() || name.starts_with(&format!("{dir}/"));
            // the folders and files under `dir`, folders made from the blobs' names
            let mut paths: Vec<(String, bool, usize)> = Vec::new();
            for b in blobs.iter().filter(|b| under(&b.name)) {
                let rel = if dir.is_empty() {
                    b.name.as_str()
                } else {
                    b.name.get(dir.len() + 1..).unwrap_or("")
                };
                let parts: Vec<&str> = rel.split('/').collect();
                let base = if dir.is_empty() { String::new() } else { format!("{dir}/") };
                for i in 1..parts.len() {
                    let folder = format!("{base}{}", parts.get(..i).unwrap_or(&[]).join("/"));
                    if (recursive || i == 1) && !paths.iter().any(|(n, _, _)| *n == folder) {
                        paths.push((folder, true, 0));
                    }
                }
                if recursive || parts.len() == 1 {
                    paths.push((b.name.clone(), false, b.bytes.len()));
                }
            }
            paths.sort();
            let (items, next) = page(&paths, q("continuation"), script.page_size);
            let next = if same { Some("m".to_string()) } else { next };
            let list: Vec<serde_json::Value> = items
                .iter()
                .map(|(n, d, len)| {
                    if *d {
                        json!({"name": n, "isDirectory": "true", "lastModified": MODIFIED, "contentLength": "0", "creationTime": "0"})
                    } else {
                        json!({"name": n, "lastModified": MODIFIED, "contentLength": len.to_string(), "creationTime": CREATED_FILE_TIME})
                    }
                })
                .collect();
            let body = json!({ "paths": list }).to_string();
            let extra: Vec<(&str, String)> = next.map(|n| ("x-ms-continuation", n)).into_iter().collect();
            send(out, 200, "application/json", body.as_bytes(), &extra)
        }
        ([c, rest @ ..], None, None) if !rest.is_empty() => {
            let name = rest.join("/");
            let blob = script
                .containers
                .iter()
                .find(|(n, _)| n == c)
                .and_then(|(_, bs)| bs.iter().find(|b| b.name == name));
            let Some(b) = blob else {
                return not_found(out, "BlobNotFound");
            };
            if script.hostile == Some(Hostile::HugeLength) {
                let h = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\n\r\n",
                    b.content_type,
                    1u64 << 40
                );
                out.write_all(h.as_bytes())?;
                out.write_all(&b.bytes)?;
                return Ok(false);
            }
            send(out, 200, &b.content_type, &b.bytes, &[])
        }
        _ => send(
            out,
            400,
            "application/xml",
            b"<?xml version=\"1.0\"?><Error><Code>InvalidQueryParameterValue</Code><Message>The request is not supported by this fake.</Message></Error>",
            &[],
        ),
    }
}

/// The answer to an authorized Table service request: `/Tables` or `/<table>()`.
fn table_answer(out: &mut TcpStream, script: &Script, req: &Request) -> std::io::Result<bool> {
    let q = |n: &str| req.query.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    match script.hostile {
        Some(Hostile::Endless) => {
            out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n")?;
            out.write_all(b"{\"value\":[")?;
            let block = "{\"TableName\":\"x\"},".repeat(256);
            while out.write_all(block.as_bytes()).is_ok() {}
            return Ok(false);
        }
        Some(Hostile::Garbage) => return send(out, 200, "application/json", b"\x00\x01 not json", &[]),
        _ => {}
    }
    let same = script.hostile == Some(Hostile::SameMarker);
    let ctype = "application/json;odata=minimalmetadata;streaming=true;charset=utf-8";
    let not_found = |out: &mut TcpStream| {
        let body = r#"{"odata.error":{"code":"TableNotFound","message":{"lang":"en-US","value":"The table specified does not exist."}}}"#;
        send(
            out,
            404,
            "application/json",
            body.as_bytes(),
            &[("x-ms-error-code", "TableNotFound".into())],
        )
    };
    let path = req.path.trim_start_matches('/');
    if path == "Tables" {
        let names: Vec<&str> = script.tables.iter().map(|(n, _)| n.as_str()).collect();
        let start = q("NextTableName")
            .and_then(|n| names.iter().position(|t| *t == n))
            .unwrap_or(0);
        let end = start.saturating_add(script.page_size.max(1)).min(names.len());
        let page: Vec<serde_json::Value> = names
            .get(start..end)
            .unwrap_or(&[])
            .iter()
            .map(|n| json!({"TableName": n}))
            .collect();
        let next = if same {
            names.first().map(|n| n.to_string())
        } else {
            names.get(end).map(|n| n.to_string())
        };
        let body = json!({"odata.metadata": "http://127.0.0.1/$metadata#Tables", "value": page}).to_string();
        let extra: Vec<(&str, String)> = next
            .map(|n| ("x-ms-continuation-NextTableName", n))
            .into_iter()
            .collect();
        return send(out, 200, ctype, body.as_bytes(), &extra);
    }
    let Some(name) = path.strip_suffix("()") else {
        return not_found(out);
    };
    let Some((_, entities)) = script.tables.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) else {
        return not_found(out);
    };
    let key =
        |e: &serde_json::Value, k: &str| e.get(k).and_then(serde_json::Value::as_str).map(str::to_string);
    let start = match (q("NextPartitionKey"), q("NextRowKey")) {
        (Some(pk), rk) => entities
            .iter()
            .position(|e| {
                key(e, "PartitionKey").as_deref() == Some(pk)
                    && (rk.is_none() || key(e, "RowKey").as_deref() == rk)
            })
            .unwrap_or(entities.len()),
        _ => 0,
    };
    let end = start.saturating_add(script.page_size.max(1)).min(entities.len());
    let page = entities.get(start..end).unwrap_or(&[]).to_vec();
    let following = if same { entities.first() } else { entities.get(end) };
    let mut extra: Vec<(&str, String)> = Vec::new();
    if let Some(e) = following {
        extra.push((
            "x-ms-continuation-NextPartitionKey",
            key(e, "PartitionKey").unwrap_or_default(),
        ));
        extra.push((
            "x-ms-continuation-NextRowKey",
            key(e, "RowKey").unwrap_or_default(),
        ));
    }
    let body =
        json!({"odata.metadata": format!("http://127.0.0.1/$metadata#{name}"), "value": page}).to_string();
    send(out, 200, ctype, body.as_bytes(), &extra)
}
