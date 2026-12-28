//! A scripted Delta Sharing server on 127.0.0.1 for tests (feature `fake-server`), its prefix
//! `/delta-sharing`: it answers the listings of shares, schemas and tables (paged by
//! `pageToken`, in pages of the script's size), a table's metadata and query (newline-delimited
//! JSON: the `protocol` line, the `metaData` line with the table's Delta schema and partition
//! columns, then one `file` line per file, each with its partition values and a pre-signed URL on
//! this server, `/files/…?sig=…`), and the files themselves. Every request but a file's must
//! carry `Authorization: Bearer <the script's token>`, else 401 with a message that repeats the
//! token it was given (so a client that shows server messages must mask it); a file request that
//! carries an `Authorization` header is refused with 400, as a pre-signed URL never needs the
//! token. Hostile modes stream an answer that never ends, repeat a page token, answer text that
//! is not JSON, or answer in the Delta response format. Written for these tests from the
//! protocol's public specification; no real sharing server is involved.
//!
//! Role: serve connector (test)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A file of a fake table: its name, its Parquet bytes and its partition values.
#[derive(Debug, Clone)]
pub struct File {
    pub name: String,
    pub bytes: Vec<u8>,
    pub partition_values: Vec<(String, Option<String>)>,
}

impl File {
    pub fn new(name: &str, bytes: Vec<u8>) -> Self {
        Self {
            name: name.into(),
            bytes,
            partition_values: Vec::new(),
        }
    }

    pub fn partition(mut self, column: &str, value: Option<&str>) -> Self {
        self.partition_values
            .push((column.into(), value.map(str::to_string)));
        self
    }
}

/// A fake shared table.
#[derive(Debug, Clone)]
pub struct Table {
    pub share: String,
    pub schema: String,
    pub name: String,
    /// The Delta schema's JSON (`schemaString`).
    pub schema_string: String,
    pub partition_columns: Vec<String>,
    pub files: Vec<File>,
}

impl Table {
    /// A table of `columns` (name, Delta type), with no file yet.
    pub fn new(share: &str, schema: &str, name: &str, columns: &[(&str, &str)]) -> Self {
        let fields: Vec<serde_json::Value> = columns
            .iter()
            .map(|(n, t)| serde_json::json!({"name": n, "type": t, "nullable": true, "metadata": {}}))
            .collect();
        Self {
            share: share.into(),
            schema: schema.into(),
            name: name.into(),
            schema_string: serde_json::json!({"type": "struct", "fields": fields}).to_string(),
            partition_columns: Vec::new(),
            files: Vec::new(),
        }
    }

    pub fn partitioned_by(mut self, column: &str) -> Self {
        self.partition_columns.push(column.into());
        self
    }

    pub fn file(mut self, f: File) -> Self {
        self.files.push(f);
        self
    }
}

/// A misbehaving answer, for the bounds of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hostile {
    /// A table's query streams lines forever (no `Content-Length`).
    Endless,
    /// Listings always say there is a next page, with the same token.
    SameToken,
    /// Every answer is text that is not JSON.
    Garbage,
    /// Tables answer in the Delta response format (`deltaProtocol`, and the capabilities header).
    DeltaFormat,
}

/// The server's token, tables and how it answers.
#[derive(Debug, Clone)]
pub struct Script {
    pub token: String,
    pub tables: Vec<Table>,
    /// Extra shares with no schema.
    pub empty_shares: Vec<String>,
    /// Items per listing page.
    pub page_size: usize,
    pub hostile: Option<Hostile>,
}

impl Script {
    pub fn new(token: &str, tables: Vec<Table>) -> Self {
        Self {
            token: token.into(),
            tables,
            empty_shares: Vec::new(),
            page_size: 1000,
            hostile: None,
        }
    }
}

/// One request the server read.
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub method: String,
    /// The path, each segment decoded (`/delta-sharing/shares/a b`).
    pub path: String,
    /// The query parameters, decoded, in order.
    pub query: Vec<(String, String)>,
    pub body: String,
    /// It carried an `Authorization` header.
    pub bearer: bool,
    pub authorized: bool,
}

/// What the server saw.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub requests: Vec<Request>,
}

/// A running server (it stops with the test process).
pub struct FakeServer {
    port: u16,
    seen: Arc<Mutex<Seen>>,
}

/// The path prefix of the server's REST API.
pub const PREFIX: &str = "/delta-sharing";

impl FakeServer {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// `http://127.0.0.1:<port>/delta-sharing`: the server's URL, the `host` of
    /// `DeltaSharing.Contents`.
    pub fn endpoint(&self) -> String {
        format!("http://127.0.0.1:{}{PREFIX}", self.port)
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
    let script = Arc::new(script);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (script, seen) = (Arc::clone(&script), Arc::clone(&s2));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(conn, &script, &seen, port);
            });
        }
    });
    Ok(FakeServer { port, seen })
}

fn decode(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        let hex = |j: usize| b.get(j).and_then(|x| char::from(*x).to_digit(16));
        match (c, hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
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

fn send(
    out: &mut TcpStream,
    status: u16,
    content_type: &str,
    extra: &str,
    body: &[u8],
) -> std::io::Result<()> {
    write!(
        out,
        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
        body.len()
    )?;
    out.write_all(body)?;
    out.flush()
}

fn error(out: &mut TcpStream, status: u16, code: &str, message: &str) -> std::io::Result<()> {
    let body = serde_json::json!({"errorCode": code, "message": message}).to_string();
    send(out, status, "application/json", "", body.as_bytes())
}

/// The distinct values in order of first appearance.
fn distinct<'a>(it: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for v in it {
        if !out.iter().any(|x| x == v) {
            out.push(v.to_string());
        }
    }
    out
}

fn page(out: &mut TcpStream, script: &Script, req: &Request, names: &[String]) -> std::io::Result<()> {
    let start: usize = req
        .query
        .iter()
        .find(|(k, _)| k == "pageToken")
        .and_then(|(_, v)| v.strip_prefix('p'))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let size = script.page_size.max(1);
    let items: Vec<serde_json::Value> = names
        .iter()
        .skip(start)
        .take(size)
        .map(|n| serde_json::json!({"name": n}))
        .collect();
    let mut body = serde_json::json!({ "items": items });
    if script.hostile == Some(Hostile::SameToken) {
        body["nextPageToken"] = "p0".into();
    } else if start + size < names.len() {
        body["nextPageToken"] = format!("p{}", start + size).into();
    }
    send(
        out,
        200,
        "application/json; charset=utf-8",
        "",
        body.to_string().as_bytes(),
    )
}

fn table_lines(t: &Table, hostile: Option<Hostile>) -> String {
    let protocol = if hostile == Some(Hostile::DeltaFormat) {
        serde_json::json!({"protocol": {"deltaProtocol": {"minReaderVersion": 3, "minWriterVersion": 7}}})
    } else {
        serde_json::json!({"protocol": {"minReaderVersion": 1}})
    };
    let meta = serde_json::json!({"metaData": {
        "id": format!("{}-{}-{}", t.share, t.schema, t.name),
        "format": {"provider": "parquet"},
        "schemaString": t.schema_string,
        "partitionColumns": t.partition_columns,
        "numFiles": t.files.len(),
    }});
    format!("{protocol}\n{meta}\n")
}

fn serve(conn: TcpStream, script: &Script, seen: &Mutex<Seen>, port: u16) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut out = conn.try_clone()?;
    let mut r = BufReader::new(conn);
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
    let header = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
    let length: usize = header("content-length")
        .and_then(|l| l.parse().ok())
        .unwrap_or(0)
        .min(1 << 20);
    let mut body = vec![0u8; length];
    r.read_exact(&mut body)?;
    let (raw_path, raw_query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let segments: Vec<String> = raw_path.trim_start_matches('/').split('/').map(decode).collect();
    let query: Vec<(String, String)> = raw_query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (n, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(n), decode(v))
        })
        .collect();
    let presented = header("authorization");
    let files = segments.first().map(String::as_str) == Some("files");
    let authorized = files || presented.as_deref() == Some(format!("Bearer {}", script.token).as_str());
    let req = Request {
        method: method.clone(),
        path: format!("/{}", segments.join("/")),
        query,
        body: String::from_utf8_lossy(&body).into_owned(),
        bearer: presented.is_some(),
        authorized,
    };
    match seen.lock() {
        Ok(mut s) => s.requests.push(req.clone()),
        Err(p) => p.into_inner().requests.push(req.clone()),
    }
    if files {
        if req.bearer {
            return error(
                &mut out,
                400,
                "TOKEN_SENT",
                "a pre-signed URL needs no Authorization header",
            );
        }
        let file = script.tables.iter().find_map(|t| {
            let [_, share, schema, table, name] = segments.as_slice() else {
                return None;
            };
            (&t.share == share && &t.schema == schema && &t.name == table)
                .then(|| t.files.iter().find(|f| &f.name == name))
                .flatten()
        });
        return match (
            file,
            req.query.iter().any(|(k, v)| k == "sig" && v == "fake-signature"),
        ) {
            (Some(f), true) => send(&mut out, 200, "application/octet-stream", "", &f.bytes),
            (Some(_), false) => error(
                &mut out,
                403,
                "SIGNATURE",
                "the pre-signed URL's signature is wrong",
            ),
            (None, _) => error(&mut out, 404, "NOT_FOUND", "no such file"),
        };
    }
    if !authorized {
        let given = presented
            .as_deref()
            .and_then(|p| p.strip_prefix("Bearer "))
            .unwrap_or("");
        return error(
            &mut out,
            401,
            "UNAUTHENTICATED",
            &format!("the bearer token {given} is not valid for this server"),
        );
    }
    if script.hostile == Some(Hostile::Garbage) {
        return send(&mut out, 200, "application/json", "", b"<html>not json</html>");
    }
    let Some(rest) = segments
        .split_first()
        .filter(|(p, _)| format!("/{p}") == PREFIX)
        .map(|(_, rest)| rest)
    else {
        return error(&mut out, 404, "NOT_FOUND", "no such path");
    };
    let tables = &script.tables;
    match (method.as_str(), rest) {
        ("GET", [s]) if s == "shares" => {
            let names = distinct(
                tables
                    .iter()
                    .map(|t| t.share.as_str())
                    .chain(script.empty_shares.iter().map(String::as_str)),
            );
            page(&mut out, script, &req, &names)
        }
        ("GET", [s, share, c]) if s == "shares" && c == "schemas" => {
            if !tables.iter().any(|t| &t.share == share) && !script.empty_shares.contains(share) {
                return error(&mut out, 404, "SHARE_DOES_NOT_EXIST", "no such share");
            }
            let names = distinct(
                tables
                    .iter()
                    .filter(|t| &t.share == share)
                    .map(|t| t.schema.as_str()),
            );
            page(&mut out, script, &req, &names)
        }
        ("GET", [s, share, c, schema, t]) if s == "shares" && c == "schemas" && t == "tables" => {
            let names = distinct(
                tables
                    .iter()
                    .filter(|t| &t.share == share && &t.schema == schema)
                    .map(|t| t.name.as_str()),
            );
            if names.is_empty() {
                return error(&mut out, 404, "SCHEMA_DOES_NOT_EXIST", "no such schema");
            }
            page(&mut out, script, &req, &names)
        }
        (m, [s, share, c, schema, t, name, what]) if s == "shares" && c == "schemas" && t == "tables" => {
            let Some(table) = tables
                .iter()
                .find(|t| &t.share == share && &t.schema == schema && &t.name == name)
            else {
                return error(&mut out, 404, "TABLE_DOES_NOT_EXIST", "no such table");
            };
            let extra = if script.hostile == Some(Hostile::DeltaFormat) {
                "delta-sharing-capabilities: responseformat=delta\r\n"
            } else {
                ""
            };
            match (m, what.as_str()) {
                ("GET", "metadata") => send(
                    &mut out,
                    200,
                    "application/x-ndjson; charset=utf-8",
                    extra,
                    table_lines(table, script.hostile).as_bytes(),
                ),
                ("POST", "query") => {
                    if script.hostile == Some(Hostile::Endless) {
                        write!(
                            out,
                            "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n{}",
                            table_lines(table, None)
                        )?;
                        let line = format!("{{\"refreshToken\":\"{}\"}}\n", "x".repeat(1000));
                        loop {
                            out.write_all(line.as_bytes())?;
                        }
                    }
                    let mut text = table_lines(table, script.hostile);
                    for f in &table.files {
                        let pv: serde_json::Map<String, serde_json::Value> = f
                            .partition_values
                            .iter()
                            .map(|(k, v)| (k.clone(), v.clone().map_or(serde_json::Value::Null, Into::into)))
                            .collect();
                        let url = format!(
                            "http://127.0.0.1:{port}/files/{}/{}/{}/{}?sig=fake-signature",
                            table.share, table.schema, table.name, f.name
                        );
                        let line = serde_json::json!({"file": {
                            "url": url, "id": f.name, "partitionValues": pv, "size": f.bytes.len(),
                        }});
                        text.push_str(&format!("{line}\n"));
                    }
                    send(
                        &mut out,
                        200,
                        "application/x-ndjson; charset=utf-8",
                        extra,
                        text.as_bytes(),
                    )
                }
                _ => error(&mut out, 404, "NOT_FOUND", "no such path"),
            }
        }
        _ => error(&mut out, 404, "NOT_FOUND", "no such path"),
    }
}
