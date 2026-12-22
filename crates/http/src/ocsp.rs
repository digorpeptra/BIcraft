//! OCSP (RFC 6960) for the client certificates of the server's own TLS: the responder a
//! certificate names is asked about it during the handshake, its signed answer checked and cached.
//! Role: validate token (server)
//!
//! [`OcspVerifier`] wraps rustls' WebPKI client verifier. The chain is verified first (with the
//! revocation lists, a certificate no list covers allowed); then the end-entity certificate's
//! status is asked of the first `http://` OCSP responder of its Authority Information Access
//! extension, by a POST (RFC 6960 appendix A) with a nonce, on the handshake's own thread, within
//! [`OCSP_TIMEOUT`]. The answer counts when it is a successful basic response signed by the
//! issuer, or by a responder certificate the issuer signed with the `id-kp-OCSPSigning` usage and
//! valid now; when it covers the certificate (its CertID); when its `thisUpdate` is not in the
//! future and its `nextUpdate` not past (five minutes of clock skew allowed); and when its nonce,
//! if it has one, is the request's. `good` lets the client in, `revoked` and `unknown` fail the
//! handshake. Without an answer that counts, [`OcspMode::Prefer`] lets the revocation lists
//! decide as without OCSP, and [`OcspMode::Require`] fails the handshake.
//!
//! Answers are cached by certificate until their `nextUpdate`, at most an hour (five minutes
//! without one); a failed ask is cached ten seconds, so a responder that is down costs one
//! timeout per certificate in that time, not one per handshake. The cache holds at most
//! [`MAX_CACHED`] certificates; the answer read is at most 64 KiB.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use aws_lc_rs::rand::SecureRandom;
use rustls::client::danger::HandshakeSignatureValid;
use rustls::pki_types::{CertificateDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, DigitallySignedStruct, DistinguishedName, Error, OtherError, SignatureScheme,
};

use crate::x509::{
    self, BIT_STRING, Cert, ENUMERATED, GENERALIZED_TIME, INTEGER, NULL, OCTET_STRING, OID, OID_OCSP_BASIC,
    OID_OCSP_NONCE, OID_SHA1, OID_SHA256, OID_SHA384, OID_SHA512, PublicKey, Reader, SEQUENCE, context,
};

/// How long the server waits for a responder: connection, request and answer together (the name
/// lookup is the system resolver's).
pub const OCSP_TIMEOUT: Duration = Duration::from_secs(5);

/// The most certificates whose answers are cached.
pub const MAX_CACHED: usize = 4096;

/// The largest answer read (the body), and the largest response head.
const MAX_ANSWER_BYTES: usize = 64 << 10;
const MAX_HEAD_BYTES: usize = 16 << 10;
/// How far a responder's clock may be ahead of or behind the server's.
const SKEW_SECS: i64 = 300;
/// How long an answer is kept at most, and one without `nextUpdate`.
const MAX_KEEP_SECS: i64 = 3600;
const NO_NEXT_UPDATE_KEEP_SECS: i64 = 300;
/// How long a failed ask is remembered before the responder is asked again.
const FAILED_KEEP_SECS: i64 = 10;

/// Whether client certificates are checked by OCSP (`--tls-client-ocsp`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OcspMode {
    /// Not checked by OCSP (the default): the revocation lists alone.
    #[default]
    Off,
    /// Checked when the certificate names a responder that answers; else the revocation lists.
    Prefer,
    /// A certificate whose status OCSP does not give fails the handshake.
    Require,
}

impl OcspMode {
    /// `off`, `prefer` or `require`.
    pub fn parse(s: &str) -> Result<OcspMode, String> {
        match s {
            "off" => Ok(OcspMode::Off),
            "prefer" => Ok(OcspMode::Prefer),
            "require" => Ok(OcspMode::Require),
            other => Err(format!("needs off, prefer or require, not `{other}`")),
        }
    }
}

/// What a responder said of a certificate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertStatus {
    Good,
    Revoked,
    Unknown,
}

/// The responder's answers, cached, and how they are asked for.
pub(crate) struct Checker {
    pub(crate) mode: OcspMode,
    pub(crate) timeout: Duration,
    cache: Mutex<HashMap<[u8; 32], Cached>>,
}

#[derive(Clone)]
struct Cached {
    answer: Result<CertStatus, String>,
    /// Unix seconds: the answer is used while `now < until`.
    until: i64,
}

impl Checker {
    pub(crate) fn new(mode: OcspMode) -> Checker {
        Checker {
            mode,
            timeout: OCSP_TIMEOUT,
            cache: Mutex::new(HashMap::new()),
        }
    }

    fn cache(&self) -> MutexGuard<'_, HashMap<[u8; 32], Cached>> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The status of the DER certificate `leaf`, which `issuer` signed, at `now` (Unix seconds):
    /// from the cache, else from its responder. The error says why there is no answer.
    pub(crate) fn status(&self, leaf: &[u8], issuer: &[u8], now: i64) -> Result<CertStatus, String> {
        let key = crate::tls::sha256(&[leaf, issuer]);
        if let Some(c) = self.cache().get(&key)
            && now < c.until
        {
            return c.answer.clone();
        }
        let (answer, until) = match self.ask(leaf, issuer, now) {
            Ok((status, until)) => (Ok(status), until),
            Err(e) => (Err(e), now.saturating_add(FAILED_KEEP_SECS)),
        };
        let mut cache = self.cache();
        if cache.len() >= MAX_CACHED && !cache.contains_key(&key) {
            cache.retain(|_, c| now < c.until);
            let soonest = cache.iter().min_by_key(|(_, c)| c.until).map(|(k, _)| *k);
            if let Some(k) = soonest.filter(|_| cache.len() >= MAX_CACHED) {
                cache.remove(&k);
            }
        }
        cache.insert(
            key,
            Cached {
                answer: answer.clone(),
                until,
            },
        );
        answer
    }

    /// Asks the responder `leaf` names: the status and until when it may be kept.
    fn ask(&self, leaf_der: &[u8], issuer_der: &[u8], now: i64) -> Result<(CertStatus, i64), String> {
        let leaf = x509::parse_cert(leaf_der).map_err(|e| format!("the client certificate: {e}"))?;
        let issuer = x509::parse_cert(issuer_der).map_err(|e| format!("its issuer's certificate: {e}"))?;
        let url = leaf
            .ocsp_urls
            .iter()
            .find(|u| u.starts_with("http://"))
            .ok_or("the certificate names no http:// OCSP responder")?;
        let mut nonce = [0u8; 16];
        aws_lc_rs::rand::SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| "no random nonce".to_string())?;
        let request = request(&leaf, &issuer, &nonce);
        let answer = post(url, &request, self.timeout).map_err(|e| format!("{url}: {e}"))?;
        check(&answer, &leaf, &issuer, &nonce, now).map_err(|e| format!("{url}: {e}"))
    }
}

/// The DER of an element: `tag`, the length, `content`.
fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let len = content.len();
    let mut out = vec![tag];
    if len < 0x80 {
        out.push(u8::try_from(len).unwrap_or_default());
    } else {
        let bytes = len.to_be_bytes();
        let skip = bytes.iter().take_while(|b| **b == 0).count();
        let used = bytes.get(skip..).unwrap_or_default();
        out.push(0x80 | u8::try_from(used.len()).unwrap_or_default());
        out.extend_from_slice(used);
    }
    out.extend_from_slice(content);
    out
}

/// The hash `alg` names (SHA-1, -256, -384, -512) of `data`.
fn digest(alg: &[u8], data: &[u8]) -> Option<aws_lc_rs::digest::Digest> {
    let alg = match alg {
        OID_SHA1 => &aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY,
        OID_SHA256 => &aws_lc_rs::digest::SHA256,
        OID_SHA384 => &aws_lc_rs::digest::SHA384,
        OID_SHA512 => &aws_lc_rs::digest::SHA512,
        _ => return None,
    };
    Some(aws_lc_rs::digest::digest(alg, data))
}

/// The OCSP request for `leaf` (RFC 6960 §4.1.1): one CertID with SHA-1 hashes, as RFC 5019
/// asks and every responder reads, and a nonce extension (RFC 8954).
fn request(leaf: &Cert<'_>, issuer: &Cert<'_>, nonce: &[u8]) -> Vec<u8> {
    let sha1 = |d: &[u8]| aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY, d);
    let alg = tlv(SEQUENCE, &[tlv(OID, OID_SHA1), vec![NULL, 0]].concat());
    let cert_id = tlv(
        SEQUENCE,
        &[
            alg,
            tlv(OCTET_STRING, sha1(issuer.subject).as_ref()),
            tlv(OCTET_STRING, sha1(issuer.key.bits).as_ref()),
            tlv(INTEGER, leaf.serial),
        ]
        .concat(),
    );
    let request_list = tlv(SEQUENCE, &tlv(SEQUENCE, &cert_id));
    let nonce_ext = tlv(
        SEQUENCE,
        &[
            tlv(OID, OID_OCSP_NONCE),
            tlv(OCTET_STRING, &tlv(OCTET_STRING, nonce)),
        ]
        .concat(),
    );
    let extensions = tlv(context(2), &tlv(SEQUENCE, &nonce_ext));
    tlv(SEQUENCE, &tlv(SEQUENCE, &[request_list, extensions].concat()))
}

/// Who signed a response (`ResponderID`).
enum Responder<'a> {
    Name(&'a [u8]),
    KeyHash(&'a [u8]),
}

impl Responder<'_> {
    fn is(&self, cert: &Cert<'_>) -> bool {
        match self {
            Responder::Name(name) => cert.subject == *name,
            Responder::KeyHash(hash) => {
                aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY, cert.key.bits)
                    .as_ref()
                    == *hash
            }
        }
    }
}

/// The certificates a response may carry that are looked at (a delegated responder's).
const MAX_RESPONSE_CERTS: usize = 4;
/// The single responses of one answer that are looked at.
const MAX_SINGLE_RESPONSES: usize = 64;

/// Checks the DER answer `body` about `leaf` (issued by `issuer`) at `now`: the status, and until
/// when it may be cached. The error says why the answer does not count.
fn check(
    body: &[u8],
    leaf: &Cert<'_>,
    issuer: &Cert<'_>,
    nonce: &[u8],
    now: i64,
) -> Result<(CertStatus, i64), String> {
    let mut top = Reader::new(x509::single(body, SEQUENCE)?.body);
    match top.expect(ENUMERATED)?.body {
        [0] => {}
        [code] => return Err(format!("the responder answered status {code} (not successful)")),
        _ => return Err("a malformed response status".into()),
    }
    let bytes = x509::single(top.expect(context(0))?.body, SEQUENCE)?;
    let mut bytes = Reader::new(bytes.body);
    if bytes.expect(OID)?.body != OID_OCSP_BASIC {
        return Err("not a basic OCSP response".into());
    }
    let basic = x509::single(bytes.expect(OCTET_STRING)?.body, SEQUENCE)?;
    let mut basic = Reader::new(basic.body);
    let tbs = basic.expect(SEQUENCE)?;
    let sig_alg = x509::algorithm(basic.expect(SEQUENCE)?)?;
    let signature = x509::bits(basic.expect(BIT_STRING)?)?;
    let mut certs = Vec::new();
    if let Some(list) = basic.optional(context(0))? {
        let mut list = Reader::new(x509::single(list.body, SEQUENCE)?.body);
        while !list.is_empty() && certs.len() < MAX_RESPONSE_CERTS {
            certs.push(list.expect(SEQUENCE)?.whole);
        }
    }

    let mut data = Reader::new(tbs.body);
    if let Some(version) = data.optional(context(0))?
        && x509::single(version.body, INTEGER)?.body != [0]
    {
        return Err("an unknown response version".into());
    }
    let id = data.next()?;
    let responder = match id.tag {
        t if t == context(1) => Responder::Name(x509::single(id.body, SEQUENCE)?.whole),
        t if t == context(2) => Responder::KeyHash(x509::single(id.body, OCTET_STRING)?.body),
        _ => return Err("a malformed responder id".into()),
    };
    data.expect(GENERALIZED_TIME)?;
    let responses = data.expect(SEQUENCE)?;
    if let Some(exts) = data.optional(context(1))? {
        let mut list = Reader::new(x509::single(exts.body, SEQUENCE)?.body);
        while !list.is_empty() {
            let mut ext = Reader::new(list.expect(SEQUENCE)?.body);
            let ext_id = ext.expect(OID)?.body;
            ext.optional(x509::BOOLEAN)?;
            let value = ext.expect(OCTET_STRING)?.body;
            // RFC 8954 wraps the nonce in an OCTET STRING; RFC 2560 responders send it bare
            if ext_id == OID_OCSP_NONCE && value != tlv(OCTET_STRING, nonce).as_slice() && value != nonce {
                return Err("the answer's nonce is not the request's".into());
            }
        }
    }

    // every single response read before the signature is checked: the parsing is the same
    // whatever the signature, so that a fuzzer reaches it
    let mut singles = Reader::new(responses.body);
    let (mut seen, mut found) = (0usize, None);
    while !singles.is_empty() && seen < MAX_SINGLE_RESPONSES {
        seen = seen.saturating_add(1);
        let mut single = Reader::new(singles.expect(SEQUENCE)?.body);
        let mut id = Reader::new(single.expect(SEQUENCE)?.body);
        let hash = x509::algorithm(id.expect(SEQUENCE)?)?;
        let (name_hash, key_hash) = (id.expect(OCTET_STRING)?.body, id.expect(OCTET_STRING)?.body);
        let serial = id.expect(INTEGER)?.body;
        let status = match single.next()?.tag {
            0x80 => CertStatus::Good,
            0xa1 => CertStatus::Revoked,
            0x82 => CertStatus::Unknown,
            _ => return Err("a malformed certificate status".into()),
        };
        let this_update = x509::time(single.expect(GENERALIZED_TIME)?)?;
        let next_update = match single.optional(context(0))? {
            Some(t) => Some(x509::time(x509::single(t.body, GENERALIZED_TIME)?)?),
            None => None,
        };
        let covers = serial == leaf.serial
            && digest(hash, issuer.subject).is_some_and(|d| d.as_ref() == name_hash)
            && digest(hash, issuer.key.bits).is_some_and(|d| d.as_ref() == key_hash);
        if covers && found.is_none() {
            found = Some((status, this_update, next_update));
        }
    }

    let signer = signer_key(&responder, issuer, &certs, now)?;
    x509::verify(&signer, sig_alg, tbs.whole, signature)
        .map_err(|e| format!("the answer's signature: {e}"))?;

    let (status, this_update, next_update) = found.ok_or("the answer does not cover the certificate")?;
    if this_update > now.saturating_add(SKEW_SECS) {
        return Err("the answer's thisUpdate is in the future".into());
    }
    if next_update.is_some_and(|n| n.saturating_add(SKEW_SECS) < now) {
        return Err("the answer is past its nextUpdate".into());
    }
    let keep = next_update.map_or(now.saturating_add(NO_NEXT_UPDATE_KEEP_SECS), |n| {
        n.min(now.saturating_add(MAX_KEEP_SECS))
    });
    Ok((status, keep))
}

/// The key that signed a response: the issuer's when it is the responder, else that of a
/// certificate of the response the issuer signed for OCSP signing, valid at `now`.
fn signer_key<'a>(
    responder: &Responder<'_>,
    issuer: &Cert<'a>,
    certs: &[&'a [u8]],
    now: i64,
) -> Result<PublicKey<'a>, String> {
    if responder.is(issuer) {
        return Ok(issuer.key);
    }
    for der in certs {
        let Ok(cert) = x509::parse_cert(der) else {
            continue;
        };
        if !responder.is(&cert) {
            continue;
        }
        if cert.issuer != issuer.subject {
            return Err("the responder's certificate is not from the issuer".into());
        }
        x509::verify(&issuer.key, cert.sig_alg, cert.tbs, cert.signature)
            .map_err(|e| format!("the responder's certificate: {e}"))?;
        if !cert.ocsp_signing {
            return Err("the responder's certificate is not for OCSP signing".into());
        }
        if now < cert.not_before || now > cert.not_after {
            return Err("the responder's certificate is not valid now".into());
        }
        return Ok(cert.key);
    }
    Err("no certificate of the responder that signed the answer".into())
}

/// The status a DER OCSP answer gives `leaf` (issued by `issuer`) for a request with `nonce`, at
/// `now`: what the server checks, for the fuzz targets.
#[doc(hidden)]
pub fn check_answer(
    body: &[u8],
    leaf: &[u8],
    issuer: &[u8],
    nonce: &[u8],
    now: i64,
) -> Result<CertStatus, String> {
    let leaf = x509::parse_cert(leaf).map_err(String::from)?;
    let issuer = x509::parse_cert(issuer).map_err(String::from)?;
    check(body, &leaf, &issuer, nonce, now).map(|(status, _)| status)
}

/// Posts `body` to the responder `url` (`http://host[:port]/path`) and returns the answer's body,
/// all within `timeout`.
fn post(url: &str, body: &[u8], timeout: Duration) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("http://").ok_or("not an http:// URL")?;
    let (authority, path) = match rest.find('/') {
        Some(i) => rest.split_at(i),
        None => (rest, "/"),
    };
    if authority.is_empty()
        || authority.contains('@')
        || !authority.bytes().all(|b| b.is_ascii_graphic())
        || !path.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err("a malformed URL".into());
    }
    let (host, port) = match authority.strip_prefix('[') {
        Some(v6) => {
            let (host, after) = v6.split_once(']').ok_or("a malformed URL")?;
            (host, after.strip_prefix(':'))
        }
        None => match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    let port = match port {
        Some(p) => p.parse::<u16>().map_err(|_| "a malformed port")?,
        None => 80,
    };
    let deadline = Instant::now().checked_add(timeout).unwrap_or_else(Instant::now);
    let left = || -> Result<Duration, String> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            Err("no answer in time".into())
        } else {
            Ok(left)
        }
    };
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("{host}: {e}"))?
        .take(4)
        .collect();
    let mut tcp = None;
    let mut why = format!("{host}: no address");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, left()?) {
            Ok(s) => {
                tcp = Some(s);
                break;
            }
            Err(e) => why = e.to_string(),
        }
    }
    let mut tcp = tcp.ok_or(why)?;
    tcp.set_write_timeout(Some(left()?)).map_err(|e| e.to_string())?;
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: application/ocsp-request\r\n\
         Accept: application/ocsp-response\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    tcp.write_all(&[head.as_bytes(), body].concat())
        .map_err(|e| e.to_string())?;
    let mut got = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        tcp.set_read_timeout(Some(left()?)).map_err(|e| e.to_string())?;
        let n = match tcp.read(&mut chunk) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                return Err("no answer in time".into());
            }
            Err(e) => return Err(e.to_string()),
        };
        got.extend_from_slice(chunk.get(..n).unwrap_or_default());
        if got.len() > MAX_HEAD_BYTES.saturating_add(MAX_ANSWER_BYTES).saturating_add(64) {
            return Err("an answer larger than 64 KiB".into());
        }
        if let Some(answer) = answer_body(&got, n == 0)? {
            return Ok(answer);
        }
    }
}

/// The body of the HTTP response in `buf` once it is complete (`eof`: nothing more comes):
/// status 200, a `Content-Length`, chunked, or until the end, at most 64 KiB.
fn answer_body(buf: &[u8], eof: bool) -> Result<Option<Vec<u8>>, String> {
    let Some(end) = crate::head_end(buf) else {
        if buf.len() > MAX_HEAD_BYTES {
            return Err("an HTTP head larger than 16 KiB".into());
        }
        return if eof {
            Err("not an HTTP answer".into())
        } else {
            Ok(None)
        };
    };
    let head = String::from_utf8_lossy(buf.get(..end).unwrap_or_default());
    let mut lines = head.lines();
    let status = lines.next().and_then(|l| l.split(' ').nth(1)).unwrap_or_default();
    if status != "200" {
        return Err(format!("the responder answered HTTP {status}"));
    }
    let (mut length, mut chunked) = (None, false);
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            length = Some(value.parse::<usize>().map_err(|_| "a malformed Content-Length")?);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.to_ascii_lowercase().contains("chunked");
        }
    }
    let rest = buf.get(end..).unwrap_or_default();
    let body = if chunked {
        dechunk(rest)?
    } else if let Some(len) = length {
        if len > MAX_ANSWER_BYTES {
            return Err("an answer larger than 64 KiB".into());
        }
        rest.get(..len).map(<[u8]>::to_vec)
    } else {
        eof.then(|| rest.to_vec())
    };
    match body {
        Some(b) if b.len() > MAX_ANSWER_BYTES => Err("an answer larger than 64 KiB".into()),
        Some(b) => Ok(Some(b)),
        None if eof => Err("the responder closed before the end of its answer".into()),
        None => Ok(None),
    }
}

/// A chunked body, once its last chunk has arrived.
fn dechunk(mut rest: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let mut out = Vec::new();
    loop {
        let Some(line_end) = rest.windows(2).position(|w| w == b"\r\n") else {
            return Ok(None);
        };
        let line = String::from_utf8_lossy(rest.get(..line_end).unwrap_or_default());
        let size = line.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size, 16).map_err(|_| "a malformed chunk size")?;
        if size > MAX_ANSWER_BYTES {
            return Err("an answer larger than 64 KiB".into());
        }
        if size == 0 {
            return Ok(Some(out));
        }
        let start = line_end.saturating_add(2);
        let Some(data) = rest.get(start..start.saturating_add(size)) else {
            return Ok(None);
        };
        out.extend_from_slice(data);
        if out.len() > MAX_ANSWER_BYTES {
            return Err("an answer larger than 64 KiB".into());
        }
        let Some(after) = rest.get(start.saturating_add(size).saturating_add(2)..) else {
            return Ok(None);
        };
        rest = after;
    }
}

/// The certificate among `candidates` that issued `leaf`: its subject is the leaf's issuer and
/// its key verifies the leaf's signature.
fn issuer_of<'c>(leaf: &[u8], candidates: impl Iterator<Item = &'c CertificateDer<'c>>) -> Option<&'c [u8]> {
    let leaf = x509::parse_cert(leaf).ok()?;
    candidates.map(|c| c.as_ref()).find(|c| {
        x509::parse_cert(c).is_ok_and(|c| {
            c.subject == leaf.issuer && x509::verify(&c.key, leaf.sig_alg, leaf.tbs, leaf.signature).is_ok()
        })
    })
}

/// The client certificate verifier with OCSP: `relaxed` (the chain, the revocation lists with a
/// certificate no list covers allowed) first, then the responder; `full` (the lists' default
/// policy) when [`OcspMode::Prefer`] gets no answer.
pub(crate) struct OcspVerifier {
    pub(crate) full: Arc<dyn ClientCertVerifier>,
    pub(crate) relaxed: Arc<dyn ClientCertVerifier>,
    pub(crate) checker: Arc<Checker>,
    /// The client CA certificates, where the issuer of a certificate signed by a CA is found.
    pub(crate) roots: Arc<Vec<CertificateDer<'static>>>,
}

impl std::fmt::Debug for OcspVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OcspVerifier")
            .field("mode", &self.checker.mode)
            .finish_non_exhaustive()
    }
}

impl ClientCertVerifier for OcspVerifier {
    fn offer_client_auth(&self) -> bool {
        self.full.offer_client_auth()
    }

    fn client_auth_mandatory(&self) -> bool {
        self.full.client_auth_mandatory()
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        self.full.root_hint_subjects()
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        self.relaxed.verify_client_cert(end_entity, intermediates, now)?;
        let secs = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
        let answer = match issuer_of(end_entity, intermediates.iter().chain(self.roots.iter())) {
            Some(issuer) => self.checker.status(end_entity, issuer, secs),
            None => Err("the certificate's issuer was not found".into()),
        };
        match answer {
            Ok(CertStatus::Good) => Ok(ClientCertVerified::assertion()),
            Ok(CertStatus::Revoked) => Err(Error::InvalidCertificate(CertificateError::Revoked)),
            Ok(CertStatus::Unknown) => Err(Error::InvalidCertificate(
                CertificateError::UnknownRevocationStatus,
            )),
            Err(why) => match self.checker.mode {
                OcspMode::Require => Err(Error::InvalidCertificate(CertificateError::Other(OtherError(
                    Arc::new(io::Error::other(format!("OCSP: {why}"))),
                )))),
                OcspMode::Prefer | OcspMode::Off => {
                    self.full.verify_client_cert(end_entity, intermediates, now)
                }
            },
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.full.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.full.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.full.supported_verify_schemes()
    }
}
