//! A scripted Amazon S3 server on 127.0.0.1 for tests (feature `fake-server`), addressed in path
//! style (`http://127.0.0.1:<port>/<bucket>/<key>`): it answers *ListBuckets* (`GET /`, paged by
//! `continuation-token`, each bucket with its `BucketRegion`), *ListObjectsV2*
//! (`GET /<bucket>?list-type=2`, with `prefix`, `delimiter` and `continuation-token`) and
//! *GetObject*, from in-memory buckets, in pages of the script's size. It checks each request's
//! AWS Signature Version 4 as S3 does, recomputed here from the request it received with its own
//! canonicalization and HMAC chain (so a bug of the client's signer is not repeated): the access
//! key id, the credential scope's date, region (the listing's region for `GET /`, the bucket's
//! for the rest) and service, the signed headers (`host`, `x-amz-date`, `x-amz-content-sha256`
//! and, when the script has one, the session token in `x-amz-security-token`) and the signature.
//! It answers 403 `InvalidAccessKeyId`, `SignatureDoesNotMatch` or `AccessDenied`, or 400
//! `AuthorizationHeaderMalformed` naming the bucket's region, otherwise. Hostile modes send a
//! listing that never ends, an object whose announced length is huge, a continuation token that
//! never changes, or a body that is not XML. Written for these tests from AWS's public API
//! reference; no real bucket is involved.
//!
//! Role: serve connector (test)

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aws_lc_rs::{digest, hmac};

/// An object of a fake bucket.
#[derive(Debug, Clone)]
pub struct Object {
    pub key: String,
    pub bytes: Vec<u8>,
}

impl Object {
    pub fn new(key: &str, bytes: &[u8]) -> Self {
        Self {
            key: key.into(),
            bytes: bytes.to_vec(),
        }
    }
}

/// A fake bucket: its name, its region and its objects.
#[derive(Debug, Clone)]
pub struct Bucket {
    pub name: String,
    pub region: String,
    pub objects: Vec<Object>,
}

/// A misbehaving answer, for the bounds of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hostile {
    /// Listings stream forever (no `Content-Length`, the XML never closes).
    Endless,
    /// Object reads announce a `Content-Length` of 1 TiB, then send a few bytes.
    HugeLength,
    /// Listings always say there is a next page, with the same token.
    SameToken,
    /// Listings are not XML.
    Garbage,
}

/// The server's credentials, buckets and how it answers.
#[derive(Debug, Clone)]
pub struct Script {
    pub key_id: String,
    pub secret: String,
    /// The session token every request must carry, if any.
    pub session_token: Option<String>,
    /// The region `GET /` (the bucket listing) is signed for.
    pub region: String,
    pub buckets: Vec<Bucket>,
    /// Items per listing page.
    pub page_size: usize,
    pub hostile: Option<Hostile>,
}

impl Script {
    /// A script whose buckets are all in `us-east-1`.
    pub fn new(key_id: &str, secret: &str, buckets: Vec<(&str, Vec<Object>)>) -> Self {
        Self {
            key_id: key_id.into(),
            secret: secret.into(),
            session_token: None,
            region: "us-east-1".into(),
            buckets: buckets
                .into_iter()
                .map(|(name, objects)| Bucket {
                    name: name.into(),
                    region: "us-east-1".into(),
                    objects,
                })
                .collect(),
            page_size: 1000,
            hostile: None,
        }
    }
}

/// One request the server read.
#[derive(Debug, Clone, Default)]
pub struct Request {
    /// The path, decoded (`/bucket/a b.csv`).
    pub path: String,
    /// The query parameters, decoded, in order.
    pub query: Vec<(String, String)>,
    /// The region of the request's credential scope.
    pub region: String,
    /// It carried `x-amz-security-token`.
    pub session_token: bool,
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

impl FakeServer {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// `http://127.0.0.1:<port>`: the endpoint of the bucket listing.
    pub fn endpoint(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// The path-style URL of `bucket` (and a folder under it).
    pub fn url(&self, bucket: &str, folder: &str) -> String {
        format!("http://127.0.0.1:{}/{bucket}/{folder}", self.port)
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
                let _ = serve(conn, &script, &seen);
            });
        }
    });
    Ok(FakeServer { port, seen })
}

fn decode(t: &str) -> String {
    crate::decode(t)
}

/// RFC 3986 unreserved bytes kept, `/` kept when `slash`, the rest `%XX`: S3's encoding,
/// written again here.
fn encode(t: &str, slash: bool) -> String {
    let mut out = String::new();
    for b in t.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') || (slash && b == b'/') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn mac(key: &[u8], data: &str) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data.as_bytes())
        .as_ref()
        .to_vec()
}

/// The parts of an `Authorization: AWS4-HMAC-SHA256 Credential=…, SignedHeaders=…, Signature=…`.
struct Auth {
    key_id: String,
    date: String,
    region: String,
    service: String,
    signed: Vec<String>,
    signature: String,
}

fn parse_auth(v: &str) -> Option<Auth> {
    let rest = v.strip_prefix("AWS4-HMAC-SHA256 ")?;
    let mut credential = None;
    let mut signed = None;
    let mut signature = None;
    for part in rest.split(',').map(str::trim) {
        let (n, v) = part.split_once('=')?;
        match n {
            "Credential" => credential = Some(v),
            "SignedHeaders" => signed = Some(v),
            "Signature" => signature = Some(v),
            _ => return None,
        }
    }
    let mut c = credential?.split('/');
    let auth = Auth {
        key_id: c.next()?.to_string(),
        date: c.next()?.to_string(),
        region: c.next()?.to_string(),
        service: c.next()?.to_string(),
        signed: signed?.split(';').map(str::to_string).collect(),
        signature: signature?.to_string(),
    };
    (c.next() == Some("aws4_request") && c.next().is_none()).then_some(auth)
}

/// What is wrong with a request's authorization, as S3's error code, if anything.
fn check(
    script: &Script,
    region: &str,
    raw_path: &str,
    raw_query: &str,
    headers: &[(String, String)],
) -> (Option<&'static str>, String) {
    let header = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    let Some(auth) = header("authorization").and_then(parse_auth) else {
        return (Some("AccessDenied"), String::new());
    };
    if auth.key_id != script.key_id {
        return (Some("InvalidAccessKeyId"), auth.region);
    }
    if auth.region != region || auth.service != "s3" {
        return (Some("AuthorizationHeaderMalformed"), auth.region);
    }
    let date_time = header("x-amz-date").unwrap_or("");
    let must = ["host", "x-amz-date", "x-amz-content-sha256"];
    let token_ok = match &script.session_token {
        Some(t) => {
            header("x-amz-security-token") == Some(t.as_str())
                && auth.signed.iter().any(|s| s == "x-amz-security-token")
        }
        None => header("x-amz-security-token").is_none(),
    };
    if !date_time.starts_with(&auth.date)
        || !token_ok
        || !must.iter().all(|m| auth.signed.iter().any(|s| s == m))
    {
        return (Some("SignatureDoesNotMatch"), auth.region);
    }
    // the canonical request, from what was received
    let mut query: Vec<(String, String)> = raw_query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (n, v) = p.split_once('=').unwrap_or((p, ""));
            (encode(&decode(n), false), encode(&decode(v), false))
        })
        .collect();
    query.sort();
    let mut canonical = format!(
        "GET\n{}\n{}\n",
        encode(&decode(raw_path), true),
        query
            .iter()
            .map(|(n, v)| format!("{n}={v}"))
            .collect::<Vec<_>>()
            .join("&")
    );
    for name in &auth.signed {
        let value = header(name)
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        canonical.push_str(&format!("{name}:{value}\n"));
    }
    canonical.push_str(&format!(
        "\n{}\n{}",
        auth.signed.join(";"),
        header("x-amz-content-sha256").unwrap_or("")
    ));
    let sts = format!(
        "AWS4-HMAC-SHA256\n{date_time}\n{}/{}/s3/aws4_request\n{}",
        auth.date,
        auth.region,
        hex(digest::digest(&digest::SHA256, canonical.as_bytes()).as_ref())
    );
    let k = mac(format!("AWS4{}", script.secret).as_bytes(), &auth.date);
    let k = mac(&k, &auth.region);
    let k = mac(&k, "s3");
    let k = mac(&k, "aws4_request");
    if hex(&mac(&k, &sts)) == auth.signature {
        (None, auth.region)
    } else {
        (Some("SignatureDoesNotMatch"), auth.region)
    }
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
        let path = decode(raw_path);
        let parts: Vec<&str> = path.trim_start_matches('/').splitn(2, '/').collect();
        let bucket_name = parts.first().copied().filter(|b| !b.is_empty());
        let bucket = bucket_name.and_then(|b| script.buckets.iter().find(|x| x.name == b));
        let region = bucket.map_or(script.region.as_str(), |b| b.region.as_str());
        let (refused, signed_region) = check(script, region, raw_path, raw_query, &headers);
        let query: Vec<(String, String)> = raw_query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (n, v) = p.split_once('=').unwrap_or((p, ""));
                (decode(n), decode(v))
            })
            .collect();
        let req = Request {
            path: path.clone(),
            query,
            region: signed_region,
            session_token: headers.iter().any(|(n, _)| n == "x-amz-security-token"),
            authorized: refused.is_none(),
        };
        match seen.lock() {
            Ok(mut s) => s.requests.push(req.clone()),
            Err(p) => p.into_inner().requests.push(req.clone()),
        }
        let keep = match refused {
            Some("AuthorizationHeaderMalformed") => {
                let body = format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Error><Code>AuthorizationHeaderMalformed</Code><Message>The \
                     authorization header is malformed; the region '{}' is wrong; expecting '{region}'</Message>\
                     <Region>{region}</Region></Error>",
                    xml_escape(&req.region)
                );
                send(&mut out, 400, "application/xml", body.as_bytes())?
            }
            Some(code) => {
                let body = format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Error><Code>{code}</Code><Message>The request was refused \
                     by the fake S3 server.</Message><AWSAccessKeyId>{}</AWSAccessKeyId></Error>",
                    xml_escape(&script.key_id)
                );
                send(&mut out, 403, "application/xml", body.as_bytes())?
            }
            None => answer(&mut out, script, &req, bucket_name, bucket, parts.get(1).copied())?,
        };
        if !keep {
            return Ok(());
        }
    }
}

fn send(out: &mut TcpStream, status: u16, ctype: &str, body: &[u8]) -> std::io::Result<bool> {
    let h = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\r\n",
        if status < 300 { "OK" } else { "Error" },
        body.len()
    );
    out.write_all(h.as_bytes())?;
    out.write_all(body)?;
    Ok(true)
}

fn error(out: &mut TcpStream, status: u16, code: &str) -> std::io::Result<bool> {
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Error><Code>{code}</Code><Message>The specified resource does not \
         exist.</Message></Error>"
    );
    send(out, status, "application/xml", body.as_bytes())
}

fn xml_escape(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

const MODIFIED: &str = "2026-12-14T09:30:05.000Z";
const CREATED: &str = "2026-12-13T08:00:00+00:00";

/// One page of `items` from the token `token` (an index): the page and the next token.
fn page<T: Clone>(items: &[T], token: Option<&str>, size: usize, same: bool) -> (Vec<T>, Option<String>) {
    let start = token.and_then(|m| m.parse::<usize>().ok()).unwrap_or(0);
    let end = start.saturating_add(size.max(1)).min(items.len());
    let next = (end < items.len()).then(|| end.to_string());
    let next = if same { Some("0".to_string()) } else { next };
    (items.get(start..end).map(<[T]>::to_vec).unwrap_or_default(), next)
}

/// The answer to an authorized request; false when the connection is to be closed.
fn answer(
    out: &mut TcpStream,
    script: &Script,
    req: &Request,
    bucket_name: Option<&str>,
    bucket: Option<&Bucket>,
    key: Option<&str>,
) -> std::io::Result<bool> {
    let q = |n: &str| req.query.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    let key = key.filter(|k| !k.is_empty());
    let listing = key.is_none();
    if listing {
        match script.hostile {
            Some(Hostile::Endless) => {
                out.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nConnection: close\r\n\r\n",
                )?;
                out.write_all(b"<ListBucketResult>")?;
                let block = "<Contents><Key>x</Key></Contents>".repeat(256);
                while out.write_all(block.as_bytes()).is_ok() {}
                return Ok(false);
            }
            Some(Hostile::Garbage) => return send(out, 200, "application/xml", b"\x00\x01 not a listing"),
            _ => {}
        }
    }
    let same = script.hostile == Some(Hostile::SameToken);
    let Some(name) = bucket_name else {
        // ListBuckets
        let (items, next) = page(&script.buckets, q("continuation-token"), script.page_size, same);
        let mut x =
            String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListAllMyBucketsResult><Buckets>");
        for b in items {
            x.push_str(&format!(
                "<Bucket><CreationDate>{CREATED}</CreationDate><Name>{}</Name><BucketRegion>{}</BucketRegion></Bucket>",
                xml_escape(&b.name),
                xml_escape(&b.region)
            ));
        }
        x.push_str("</Buckets><Owner><ID>fake-owner</ID></Owner>");
        if let Some(n) = next {
            x.push_str(&format!("<ContinuationToken>{n}</ContinuationToken>"));
        }
        x.push_str("</ListAllMyBucketsResult>");
        return send(out, 200, "application/xml", x.as_bytes());
    };
    let Some(bucket) = bucket else {
        return error(out, 404, "NoSuchBucket");
    };
    if let Some(key) = key {
        let Some(o) = bucket.objects.iter().find(|o| o.key == key) else {
            return error(out, 404, "NoSuchKey");
        };
        if script.hostile == Some(Hostile::HugeLength) {
            let h = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
                1u64 << 40
            );
            out.write_all(h.as_bytes())?;
            out.write_all(&o.bytes)?;
            return Ok(false);
        }
        return send(out, 200, "application/octet-stream", &o.bytes);
    }
    if q("list-type") != Some("2") {
        return error(out, 400, "InvalidArgument");
    }
    // ListObjectsV2: the keys under the prefix, those past the delimiter grouped
    let prefix = q("prefix").unwrap_or("");
    let delimiter = q("delimiter").filter(|d| !d.is_empty());
    let mut entries: Vec<(String, Option<&Object>)> = Vec::new();
    let mut objects: Vec<&Object> = bucket.objects.iter().collect();
    objects.sort_by(|a, b| a.key.cmp(&b.key));
    for o in objects {
        let Some(rest) = o.key.strip_prefix(prefix) else {
            continue;
        };
        match delimiter.and_then(|d| rest.find(d).map(|i| (i, d))) {
            Some((i, d)) => {
                let common = format!("{prefix}{}{d}", rest.get(..i).unwrap_or(""));
                if !entries.iter().any(|(k, o)| o.is_none() && *k == common) {
                    entries.push((common, None));
                }
            }
            None => entries.push((o.key.clone(), Some(o))),
        }
    }
    let (items, next) = page(&entries, q("continuation-token"), script.page_size, same);
    let mut x = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\
         <Name>{}</Name><Prefix>{}</Prefix><KeyCount>{}</KeyCount><MaxKeys>1000</MaxKeys><IsTruncated>{}</IsTruncated>",
        xml_escape(name),
        xml_escape(prefix),
        items.len(),
        next.is_some()
    );
    for (k, o) in &items {
        match o {
            Some(o) => x.push_str(&format!(
                "<Contents><Key>{}</Key><LastModified>{MODIFIED}</LastModified><ETag>\"0x1\"</ETag><Size>{}</Size>\
                 <StorageClass>STANDARD</StorageClass></Contents>",
                xml_escape(k),
                o.bytes.len()
            )),
            None => x.push_str(&format!(
                "<CommonPrefixes><Prefix>{}</Prefix></CommonPrefixes>",
                xml_escape(k)
            )),
        }
    }
    if let Some(n) = next {
        x.push_str(&format!("<NextContinuationToken>{n}</NextContinuationToken>"));
    }
    x.push_str("</ListBucketResult>");
    send(out, 200, "application/xml", x.as_bytes())
}
