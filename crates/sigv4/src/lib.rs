//! L0: AWS Signature Version 4, the request signing of Amazon Web Services' REST APIs, shared by
//! BIcraft's AWS connectors (Amazon S3 today; Amazon Athena and Amazon OpenSearch Service can
//! sign with it too).
//!
//! Written from AWS's public documentation: *Create a signed AWS API request* (IAM User Guide)
//! and Amazon S3's *Signature Calculations for the Authorization Header: Transferring Payload in a
//! Single Chunk*, whose worked examples are this module's known-answer tests. A request is signed
//! in four steps:
//!
//! 1. the canonical request: the method, the URI-encoded path, the query parameters encoded and
//!    sorted, the signed headers (lower case, trimmed, sorted, each `name:value\n`), their names
//!    joined by `;`, and the hex SHA-256 of the payload ([`canonical_request`]);
//! 2. the string to sign: `AWS4-HMAC-SHA256`, the request time (`YYYYMMDDTHHMMSSZ`), the
//!    credential scope (`date/region/service/aws4_request`) and the hex SHA-256 of the canonical
//!    request ([`string_to_sign`]);
//! 3. the signing key: HMAC-SHA256 chained from `"AWS4" + secret` over the date, the region, the
//!    service and `aws4_request` ([`signing_key`]);
//! 4. the signature, the lower-case hex HMAC-SHA256 of the string to sign under that key, in the
//!    `Authorization` header ([`sign`]).
//!
//! The secret access key and the session token never appear in a `Debug` output, an error or the
//! signed result (only the key id and the signature do). Pure computation: no clock, no I/O; the
//! caller gives the request time.
//!
//! Role: authorize request

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::sync::Arc;

use aws_lc_rs::{digest, hmac};

/// The signing algorithm's name, first line of the string to sign.
pub const ALGORITHM: &str = "AWS4-HMAC-SHA256";

/// The hex SHA-256 of an empty payload (a GET's), as AWS's documentation gives it.
pub const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// Longest access key id accepted (AWS's IAM API allows 16 to 128 characters).
const MAX_KEY_ID: usize = 128;
/// Longest secret access key accepted (AWS's are 40 characters).
const MAX_SECRET: usize = 256;
/// Longest session token accepted (temporary credentials' tokens run to a few KiB).
const MAX_TOKEN: usize = 16 * 1024;
/// Most headers one request signs.
const MAX_HEADERS: usize = 64;

/// AWS access key credentials: the access key id, the secret access key and, for temporary
/// credentials, the session token. `Debug` shows none of them.
#[derive(Clone)]
pub struct AccessKey {
    id: Arc<str>,
    secret: Arc<str>,
    session_token: Option<Arc<str>>,
}

impl AccessKey {
    /// Credentials as typed, trimmed: an id of 16 to 128 letters and digits, a secret of 1 to 256
    /// visible ASCII characters, and an optional session token of visible ASCII (empty: none).
    pub fn new(id: &str, secret: &str, session_token: Option<&str>) -> Result<Self, String> {
        let id = id.trim();
        if !(16..=MAX_KEY_ID).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(format!(
                "an AWS access key id is 16 to {MAX_KEY_ID} letters and digits (AKIA…)"
            ));
        }
        let secret = secret.trim();
        if secret.is_empty() || secret.len() > MAX_SECRET || !secret.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(format!(
                "an AWS secret access key is 1 to {MAX_SECRET} visible ASCII characters"
            ));
        }
        let session_token = match session_token.map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) if t.len() > MAX_TOKEN || !t.bytes().all(|b| b.is_ascii_graphic()) => {
                return Err(format!(
                    "an AWS session token is at most {MAX_TOKEN} visible ASCII characters"
                ));
            }
            t => t.map(Arc::from),
        };
        Ok(Self {
            id: Arc::from(id),
            secret: Arc::from(secret),
            session_token,
        })
    }

    /// The access key id (it travels in the `Authorization` header; not a secret).
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The session token of temporary credentials, sent as `x-amz-security-token`.
    pub fn session_token(&self) -> Option<&str> {
        self.session_token.as_deref()
    }

    /// `message` with the secret access key and the session token masked.
    pub fn scrub(&self, message: &str) -> String {
        let mut m = message.replace(&*self.secret, "***");
        if let Some(t) = &self.session_token {
            m = m.replace(&**t, "***");
        }
        m
    }
}

impl std::fmt::Debug for AccessKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccessKey(***)")
    }
}

/// `text` URI-encoded as SigV4 asks: every byte but `A-Z a-z 0-9 - . _ ~` as `%XX` (upper-case
/// hex), `/` kept unless `encode_slash` (kept in an object key's path, encoded in a query value).
pub fn uri_encode(text: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') || (b == b'/' && !encode_slash)
        {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(hex_digit(b >> 4));
            out.push(hex_digit(b & 0x0f));
        }
    }
    out
}

fn hex_digit(n: u8) -> char {
    char::from(if n < 10 { b'0' + n } else { b'A' + (n - 10) })
}

/// `bytes` as lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// The lower-case hex SHA-256 of `bytes` (a payload's hash).
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, bytes).as_ref())
}

/// One request to sign.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// `GET`, `PUT`, `POST`, …
    pub method: &'a str,
    /// The path as sent, already URI-encoded ([`uri_encode`] with `/` kept); empty means `/`.
    pub path: &'a str,
    /// The query parameters, decoded: each is encoded here (`/` too) and they are sorted.
    pub query: &'a [(&'a str, &'a str)],
    /// The headers to sign, `host` among them (with `:port` when the URL names one).
    pub headers: &'a [(&'a str, &'a str)],
    /// The hex SHA-256 of the payload ([`EMPTY_SHA256`] for none), or `UNSIGNED-PAYLOAD`.
    pub payload_hash: &'a str,
}

/// Where and when a request is signed.
#[derive(Debug, Clone, Copy)]
pub struct Scope<'a> {
    /// The request time in UTC, `YYYYMMDDTHHMMSSZ` (the `x-amz-date` header's value).
    pub date_time: &'a str,
    /// The region (`us-east-1`).
    pub region: &'a str,
    /// The service (`s3`).
    pub service: &'a str,
}

impl Scope<'_> {
    /// The date (`YYYYMMDD`) of the request time, checked.
    fn date(&self) -> Result<&str, String> {
        let b = self.date_time.as_bytes();
        let ok = b.len() == 16
            && b.get(8) == Some(&b'T')
            && b.get(15) == Some(&b'Z')
            && b.iter()
                .enumerate()
                .all(|(i, c)| i == 8 || i == 15 || c.is_ascii_digit());
        if !ok {
            return Err("a SigV4 request time is YYYYMMDDTHHMMSSZ".into());
        }
        for (what, v) in [("region", self.region), ("service", self.service)] {
            if v.is_empty()
                || v.len() > 64
                || !v
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            {
                return Err(format!(
                    "a SigV4 {what} is lower-case letters, digits and hyphens"
                ));
            }
        }
        self.date_time
            .get(..8)
            .ok_or_else(|| "a SigV4 request time is YYYYMMDDTHHMMSSZ".to_string())
    }

    /// `date/region/service/aws4_request`.
    pub fn credential_scope(&self) -> Result<String, String> {
        Ok(format!(
            "{}/{}/{}/aws4_request",
            self.date()?,
            self.region,
            self.service
        ))
    }
}

/// The canonical query string: each name and value encoded (`/` too), sorted by name then value
/// after encoding, `name=value` joined by `&` (an empty value keeps its `=`).
pub fn canonical_query(query: &[(&str, &str)]) -> String {
    let mut pairs: Vec<(String, String)> = query
        .iter()
        .map(|(n, v)| (uri_encode(n, true), uri_encode(v, true)))
        .collect();
    pairs.sort();
    pairs
        .iter()
        .map(|(n, v)| format!("{n}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// A header value as signed: trimmed, runs of spaces made one.
fn header_value(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for word in v.split(' ').filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word.trim_matches(|c: char| c.is_ascii_whitespace()));
    }
    out
}

/// The canonical request of `req`, and its signed headers (`host;x-amz-date`, …).
pub fn canonical_request(req: &Request<'_>) -> Result<(String, String), String> {
    if req.headers.len() > MAX_HEADERS {
        return Err(format!("a SigV4 request signs at most {MAX_HEADERS} headers"));
    }
    let mut headers: Vec<(String, String)> = Vec::with_capacity(req.headers.len());
    for (n, v) in req.headers {
        let name = n.trim().to_ascii_lowercase();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic() && b != b':') {
            return Err("a signed header's name is visible ASCII without `:`".into());
        }
        let value = header_value(v);
        if value.contains(['\r', '\n']) {
            return Err(format!("the header `{name}` has a line break"));
        }
        match headers.iter_mut().find(|(m, _)| *m == name) {
            // a repeated header: its values joined by commas, in order
            Some((_, old)) => {
                old.push(',');
                old.push_str(&value);
            }
            None => headers.push((name, value)),
        }
    }
    headers.sort_by(|a, b| a.0.cmp(&b.0));
    if !headers.iter().any(|(n, _)| n == "host") {
        return Err("a SigV4 request signs its `host` header".into());
    }
    let signed = headers
        .iter()
        .map(|(n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join(";");
    let mut canonical = String::new();
    canonical.push_str(req.method);
    canonical.push('\n');
    canonical.push_str(if req.path.is_empty() { "/" } else { req.path });
    canonical.push('\n');
    canonical.push_str(&canonical_query(req.query));
    canonical.push('\n');
    for (n, v) in &headers {
        canonical.push_str(n);
        canonical.push(':');
        canonical.push_str(v);
        canonical.push('\n');
    }
    canonical.push('\n');
    canonical.push_str(&signed);
    canonical.push('\n');
    canonical.push_str(req.payload_hash);
    Ok((canonical, signed))
}

/// The string to sign of a canonical request.
pub fn string_to_sign(scope: &Scope<'_>, canonical: &str) -> Result<String, String> {
    Ok(format!(
        "{ALGORITHM}\n{}\n{}\n{}",
        scope.date_time,
        scope.credential_scope()?,
        sha256_hex(canonical.as_bytes())
    ))
}

fn mac(key: &[u8], data: &str) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data.as_bytes())
        .as_ref()
        .to_vec()
}

/// The signing key of `key`'s secret for the scope's date, region and service.
pub fn signing_key(key: &AccessKey, scope: &Scope<'_>) -> Result<Vec<u8>, String> {
    let date = scope.date()?;
    let k_date = mac(format!("AWS4{}", key.secret).as_bytes(), date);
    let k_region = mac(&k_date, scope.region);
    let k_service = mac(&k_region, scope.service);
    Ok(mac(&k_service, "aws4_request"))
}

/// A signed request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    /// The `Authorization` header's value.
    pub authorization: String,
    /// The signature, lower-case hex.
    pub signature: String,
    /// The signed headers' names, joined by `;`.
    pub signed_headers: String,
}

/// Signs `req` with `key` for `scope`.
pub fn sign(key: &AccessKey, scope: &Scope<'_>, req: &Request<'_>) -> Result<Signed, String> {
    let (canonical, signed_headers) = canonical_request(req)?;
    let sts = string_to_sign(scope, &canonical)?;
    let signature = hex(&mac(&signing_key(key, scope)?, &sts));
    Ok(Signed {
        authorization: format!(
            "{ALGORITHM} Credential={}/{},SignedHeaders={signed_headers},Signature={signature}",
            key.id,
            scope.credential_scope()?
        ),
        signature,
        signed_headers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // The example credentials, bucket and time of Amazon S3's SigV4 documentation (*Signature
    // Calculations for the Authorization Header: Transferring Payload in a Single Chunk*, section
    // *Examples*): published test values, not secrets.
    const ID: &str = "AKIAIOSFODNN7EXAMPLE";
    const SECRET: &str = "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY";
    const SCOPE: Scope<'static> = Scope {
        date_time: "20130524T000000Z",
        region: "us-east-1",
        service: "s3",
    };
    const HOST: &str = "examplebucket.s3.amazonaws.com";

    fn key() -> AccessKey {
        AccessKey::new(ID, SECRET, None).unwrap()
    }

    fn get(path: &str, query: &[(&str, &str)], extra: &[(&str, &str)]) -> Signed {
        let mut headers = vec![
            ("Host", HOST),
            ("x-amz-date", "20130524T000000Z"),
            ("x-amz-content-sha256", EMPTY_SHA256),
        ];
        headers.extend_from_slice(extra);
        let req = Request {
            method: "GET",
            path,
            query,
            headers: &headers,
            payload_hash: EMPTY_SHA256,
        };
        sign(&key(), &SCOPE, &req).unwrap()
    }

    #[test]
    fn get_object_example() {
        let headers = [
            ("Host", HOST),
            ("Range", "bytes=0-9 "),
            ("x-amz-content-sha256", EMPTY_SHA256),
            ("x-amz-date", " 20130524T000000Z "),
        ];
        let req = Request {
            method: "GET",
            path: "/test.txt",
            query: &[],
            headers: &headers,
            payload_hash: EMPTY_SHA256,
        };
        let (canonical, signed) = canonical_request(&req).unwrap();
        assert_eq!(
            canonical,
            format!(
                "GET\n/test.txt\n\nhost:{HOST}\nrange:bytes=0-9\nx-amz-content-sha256:{EMPTY_SHA256}\n\
                 x-amz-date:20130524T000000Z\n\nhost;range;x-amz-content-sha256;x-amz-date\n{EMPTY_SHA256}"
            )
        );
        assert_eq!(signed, "host;range;x-amz-content-sha256;x-amz-date");
        assert_eq!(
            string_to_sign(&SCOPE, &canonical).unwrap(),
            "AWS4-HMAC-SHA256\n20130524T000000Z\n20130524/us-east-1/s3/aws4_request\n\
             7344ae5b7ee6c3e7e6b0fe0640412a37625d1fbfff95c48bbb2dc43964946972"
        );
        let s = sign(&key(), &SCOPE, &req).unwrap();
        assert_eq!(
            s.authorization,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,\
             SignedHeaders=host;range;x-amz-content-sha256;x-amz-date,\
             Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn list_and_subresource_examples() {
        // Get Bucket (List Objects): `?max-keys=2&prefix=J`, sorted
        assert_eq!(
            get("/", &[("prefix", "J"), ("max-keys", "2")], &[]).signature,
            "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"
        );
        // GET Bucket Lifecycle: a subresource keeps its `=`
        assert_eq!(
            get("", &[("lifecycle", "")], &[]).signature,
            "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543"
        );
    }

    #[test]
    fn put_object_example() {
        let payload = sha256_hex(b"Welcome to Amazon S3.");
        assert_eq!(
            payload,
            "44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072"
        );
        let headers = [
            ("Host", HOST),
            ("Date", "Fri, 24 May 2013 00:00:00 GMT"),
            ("x-amz-date", "20130524T000000Z"),
            ("x-amz-storage-class", "REDUCED_REDUNDANCY"),
            ("x-amz-content-sha256", payload.as_str()),
        ];
        let req = Request {
            method: "PUT",
            path: &format!("/{}", uri_encode("test$file.text", false)),
            query: &[],
            headers: &headers,
            payload_hash: &payload,
        };
        assert_eq!(
            sign(&key(), &SCOPE, &req).unwrap().signature,
            "98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd"
        );
    }

    #[test]
    fn encoding_and_checks() {
        assert_eq!(uri_encode("a b/c~é", false), "a%20b/c~%C3%A9");
        assert_eq!(uri_encode("a/b", true), "a%2Fb");
        assert_eq!(
            canonical_query(&[("prefix", "a b/"), ("list-type", "2"), ("delimiter", "/")]),
            "delimiter=%2F&list-type=2&prefix=a%20b%2F"
        );
        assert!(AccessKey::new("short", SECRET, None).is_err());
        assert!(AccessKey::new(ID, "", None).is_err());
        assert!(AccessKey::new(ID, SECRET, Some("bad token\n")).is_err());
        let k = AccessKey::new(ID, SECRET, Some("FwoGZXIvYXdzEXAMPLETOKEN")).unwrap();
        assert!(!format!("{k:?}").contains("EXAMPLEKEY"));
        assert!(!format!("{k:?}").contains("EXAMPLETOKEN"));
        assert_eq!(
            k.scrub(&format!("x {SECRET} y FwoGZXIvYXdzEXAMPLETOKEN")),
            "x *** y ***"
        );
        let req = Request {
            method: "GET",
            path: "/",
            query: &[],
            headers: &[("x-amz-date", "20130524T000000Z")],
            payload_hash: EMPTY_SHA256,
        };
        assert!(sign(&k, &SCOPE, &req).is_err(), "no host header");
        let bad = Scope {
            date_time: "2013-05-24",
            ..SCOPE
        };
        assert!(bad.credential_scope().is_err());
        let bad = Scope {
            region: "US East",
            ..SCOPE
        };
        assert!(bad.credential_scope().is_err());
    }
}
