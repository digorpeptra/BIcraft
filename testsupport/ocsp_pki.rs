//! A test PKI for the OCSP tests of client certificates (`bicraft-http`'s `ocsp_tests.rs`,
//! `bicraft-mcp`'s `tests/http_tls.rs`, the fuzz smoke test): a CA, client certificates naming a
//! responder in their Authority Information Access, a delegated responder certificate, signed OCSP
//! answers (RFC 6960) and a fake responder on loopback. Everything is generated at run time with
//! ring's ECDSA P-256 keys, encoded by hand in DER here, and thrown away with the process: no key
//! is kept anywhere, nothing comes from another product.
#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};

const OID_CN: &[u8] = &[0x55, 0x04, 0x03];
const OID_EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_ECDSA_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
const OID_BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1d, 0x13];
const OID_KEY_USAGE: &[u8] = &[0x55, 0x1d, 0x0f];
const OID_EKU: &[u8] = &[0x55, 0x1d, 0x25];
const OID_SAN: &[u8] = &[0x55, 0x1d, 0x11];
const OID_AIA: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x01, 0x01];
const OID_AD_OCSP: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01];
const OID_OCSP_BASIC: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x01];
const OID_OCSP_NONCE: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x02];
const OID_SHA1: &[u8] = &[0x2b, 0x0e, 0x03, 0x02, 0x1a];
pub const KP_SERVER_AUTH: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];
pub const KP_CLIENT_AUTH: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x02];
pub const KP_OCSP_SIGNING: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x09];

/// The DER of an element.
pub fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let len = content.len();
    if len < 0x80 {
        out.push(len as u8);
    } else if len < 0x100 {
        out.extend_from_slice(&[0x81, len as u8]);
    } else if len < 0x10000 {
        out.extend_from_slice(&[0x82, (len >> 8) as u8, len as u8]);
    } else {
        out.extend_from_slice(&[0x83, (len >> 16) as u8, (len >> 8) as u8, len as u8]);
    }
    out.extend_from_slice(content);
    out
}

fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
    tlv(0x30, &parts.concat())
}

fn oid(o: &[u8]) -> Vec<u8> {
    tlv(0x06, o)
}

fn integer(n: u64) -> Vec<u8> {
    let bytes = n.to_be_bytes();
    let skip = bytes.iter().take_while(|b| **b == 0).count().min(7);
    let mut v = bytes[skip..].to_vec();
    if v[0] & 0x80 != 0 {
        v.insert(0, 0);
    }
    tlv(0x02, &v)
}

fn bit_string(bits: &[u8]) -> Vec<u8> {
    tlv(0x03, &[&[0u8][..], bits].concat())
}

fn sha1(data: &[u8]) -> Vec<u8> {
    aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY, data)
        .as_ref()
        .to_vec()
}

/// An ECDSA P-256 key made for this run.
pub struct Key {
    pair: EcdsaKeyPair,
    pub pkcs8: Vec<u8>,
}

impl Key {
    pub fn new() -> Key {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng)
            .unwrap()
            .as_ref()
            .to_vec();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &pkcs8).unwrap();
        Key { pair, pkcs8 }
    }

    /// The public key (the uncompressed point).
    pub fn point(&self) -> &[u8] {
        self.pair.public_key().as_ref()
    }

    fn spki(&self) -> Vec<u8> {
        seq(&[
            seq(&[oid(OID_EC_PUBLIC_KEY), oid(OID_P256)]),
            bit_string(self.point()),
        ])
    }

    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.pair
            .sign(&SystemRandom::new(), message)
            .unwrap()
            .as_ref()
            .to_vec()
    }
}

/// A Name holding one common name.
pub fn name(cn: &str) -> Vec<u8> {
    seq(&[tlv(0x31, &seq(&[oid(OID_CN), tlv(0x0c, cn.as_bytes())]))])
}

/// What a certificate says.
pub struct Spec<'a> {
    pub serial: u64,
    pub subject: &'a str,
    pub issuer: &'a str,
    /// The certified key, and the key that signs.
    pub key: &'a Key,
    pub signer: &'a Key,
    pub ca: bool,
    pub usages: &'a [&'a [u8]],
    pub ocsp_url: Option<&'a str>,
    /// A DNS name the certificate is for (a server).
    pub dns_name: Option<&'a str>,
    /// UTCTime, `YYMMDDHHMMSSZ`.
    pub not_before: &'a str,
    pub not_after: &'a str,
}

impl Spec<'_> {
    /// A client certificate valid from 2020 to 2049.
    pub fn client<'a>(
        serial: u64,
        subject: &'a str,
        key: &'a Key,
        ca: &'a Key,
        url: Option<&'a str>,
    ) -> Spec<'a> {
        Spec {
            serial,
            subject,
            issuer: "bicraft ocsp test CA",
            key,
            signer: ca,
            ca: false,
            usages: &[KP_CLIENT_AUTH],
            ocsp_url: url,
            dns_name: None,
            not_before: "200101000000Z",
            not_after: "491231235959Z",
        }
    }
}

/// The DER certificate `spec` describes.
pub fn cert(spec: &Spec<'_>) -> Vec<u8> {
    let sig_alg = seq(&[oid(OID_ECDSA_SHA256)]);
    let mut exts = Vec::new();
    let critical = tlv(0x01, &[0xff]);
    if spec.ca {
        exts.push(seq(&[
            oid(OID_BASIC_CONSTRAINTS),
            critical.clone(),
            tlv(0x04, &seq(&[tlv(0x01, &[0xff])])),
        ]));
        // keyCertSign and cRLSign
        exts.push(seq(&[
            oid(OID_KEY_USAGE),
            critical.clone(),
            tlv(0x04, &tlv(0x03, &[0x01, 0x06])),
        ]));
    } else {
        // digitalSignature
        exts.push(seq(&[
            oid(OID_KEY_USAGE),
            critical,
            tlv(0x04, &tlv(0x03, &[0x07, 0x80])),
        ]));
    }
    if !spec.usages.is_empty() {
        let list: Vec<Vec<u8>> = spec.usages.iter().map(|u| oid(u)).collect();
        exts.push(seq(&[oid(OID_EKU), tlv(0x04, &seq(&list))]));
    }
    if let Some(url) = spec.ocsp_url {
        let access = seq(&[seq(&[oid(OID_AD_OCSP), tlv(0x86, url.as_bytes())])]);
        exts.push(seq(&[oid(OID_AIA), tlv(0x04, &access)]));
    }
    if let Some(dns) = spec.dns_name {
        exts.push(seq(&[
            oid(OID_SAN),
            tlv(0x04, &seq(&[tlv(0x82, dns.as_bytes())])),
        ]));
    }
    let tbs = seq(&[
        tlv(0xa0, &integer(2)),
        integer(spec.serial),
        sig_alg.clone(),
        name(spec.issuer),
        seq(&[
            tlv(0x17, spec.not_before.as_bytes()),
            tlv(0x17, spec.not_after.as_bytes()),
        ]),
        name(spec.subject),
        spec.key.spki(),
        tlv(0xa3, &seq(&exts)),
    ]);
    let signature = spec.signer.sign(&tbs);
    seq(&[tbs, sig_alg, bit_string(&signature)])
}

/// The test CA: its key and its self-signed certificate.
pub fn ca() -> (Key, Vec<u8>) {
    let key = Key::new();
    let der = cert(&Spec {
        serial: 1,
        subject: "bicraft ocsp test CA",
        issuer: "bicraft ocsp test CA",
        key: &key,
        signer: &key,
        ca: true,
        usages: &[],
        ocsp_url: None,
        dns_name: None,
        not_before: "200101000000Z",
        not_after: "491231235959Z",
    });
    (key, der)
}

/// A server certificate for `localhost` signed by the CA `ca`, and its key, both as PEM.
pub fn server(ca: &Key) -> (Vec<u8>, Vec<u8>) {
    server_named(ca, "localhost")
}

/// [`server`] for the host `name`.
pub fn server_named(ca: &Key, name: &str) -> (Vec<u8>, Vec<u8>) {
    let key = Key::new();
    let der = cert(&Spec {
        serial: 2,
        subject: name,
        issuer: "bicraft ocsp test CA",
        key: &key,
        signer: ca,
        ca: false,
        usages: &[KP_SERVER_AUTH],
        ocsp_url: None,
        dns_name: Some(name),
        not_before: "200101000000Z",
        not_after: "491231235959Z",
    });
    (pem("CERTIFICATE", &der), pem("PRIVATE KEY", &key.pkcs8))
}

/// A certificate for `localhost` that its own key signed, marked as an authority's when `ca` (as
/// `openssl req -x509` does), valid until `not_after`, and the key.
pub fn self_signed(ca: bool, not_after: &str) -> (Vec<u8>, Key) {
    let key = Key::new();
    let der = cert(&Spec {
        serial: 3,
        subject: "self",
        issuer: "self",
        key: &key,
        signer: &key,
        ca,
        usages: &[],
        ocsp_url: None,
        dns_name: Some("localhost"),
        not_before: "200101000000Z",
        not_after,
    });
    (der, key)
}

/// PEM text of a DER element.
pub fn pem(label: &str, der: &[u8]) -> Vec<u8> {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::new();
    for chunk in der.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                b64.push(ABC[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                b64.push('=');
            }
        }
    }
    let mut out = format!("-----BEGIN {label}-----\n");
    for line in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(line).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out.into_bytes()
}

/// The status an answer gives.
#[derive(Clone, Copy)]
pub enum Status {
    Good,
    Revoked,
    Unknown,
}

/// What an OCSP answer says, and who signs it.
pub struct Answer<'a> {
    pub status: Status,
    pub serial: u64,
    /// The certificate's issuer: its name and key (the CertID's hashes).
    pub issuer: &'a str,
    pub issuer_key: &'a Key,
    /// The responder: its name (byName), its key, and the certificates sent along.
    pub responder: &'a str,
    pub signer: &'a Key,
    pub certs: Vec<Vec<u8>>,
    /// GeneralizedTime, `YYYYMMDDHHMMSSZ`.
    pub this_update: &'a str,
    pub next_update: Option<&'a str>,
    pub nonce: Option<&'a [u8]>,
    /// Signs other bytes than the response data.
    pub bad_signature: bool,
}

impl<'a> Answer<'a> {
    /// A `status` answer about `serial` signed by the CA itself, valid from 2020 to 2099.
    pub fn by_ca(status: Status, serial: u64, ca: &'a Key) -> Answer<'a> {
        Answer {
            status,
            serial,
            issuer: "bicraft ocsp test CA",
            issuer_key: ca,
            responder: "bicraft ocsp test CA",
            signer: ca,
            certs: Vec::new(),
            this_update: "20200101000000Z",
            next_update: Some("20990101000000Z"),
            nonce: None,
            bad_signature: false,
        }
    }
}

/// The DER OCSP response `a` describes.
pub fn answer(a: &Answer<'_>) -> Vec<u8> {
    let time = |t: &str| tlv(0x18, t.as_bytes());
    let cert_id = seq(&[
        seq(&[oid(OID_SHA1), tlv(0x05, &[])]),
        tlv(0x04, &sha1(&name(a.issuer))),
        tlv(0x04, &sha1(a.issuer_key.point())),
        integer(a.serial),
    ]);
    let status = match a.status {
        Status::Good => tlv(0x80, &[]),
        Status::Revoked => tlv(0xa1, &time("20210101000000Z")),
        Status::Unknown => tlv(0x82, &[]),
    };
    let mut single = vec![cert_id, status, time(a.this_update)];
    if let Some(next) = a.next_update {
        single.push(tlv(0xa0, &time(next)));
    }
    let mut data = vec![
        tlv(0xa1, &name(a.responder)),
        time(a.this_update),
        seq(&[seq(&single)]),
    ];
    if let Some(nonce) = a.nonce {
        let ext = seq(&[oid(OID_OCSP_NONCE), tlv(0x04, &tlv(0x04, nonce))]);
        data.push(tlv(0xa1, &seq(&[ext])));
    }
    let tbs = seq(&data);
    let signed = if a.bad_signature {
        [tbs.as_slice(), b"x"].concat()
    } else {
        tbs.clone()
    };
    let mut basic = vec![
        tbs,
        seq(&[oid(OID_ECDSA_SHA256)]),
        bit_string(&a.signer.sign(&signed)),
    ];
    if !a.certs.is_empty() {
        basic.push(tlv(0xa0, &seq(&a.certs)));
    }
    let bytes = seq(&[oid(OID_OCSP_BASIC), tlv(0x04, &seq(&basic))]);
    seq(&[tlv(0x0a, &[0]), tlv(0xa0, &bytes)])
}

/// What the fake responder answers on a path.
#[derive(Clone)]
pub enum Reply {
    /// These bytes as the whole HTTP response.
    Raw(Vec<u8>),
    /// Never answers (the connection stays open).
    Hang,
}

/// A 200 response carrying `body`.
pub fn ok(body: &[u8]) -> Reply {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/ocsp-response\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    Reply::Raw([head.as_bytes(), body].concat())
}

/// A fake OCSP responder on loopback: each path's reply, and how many requests each path got.
pub struct Responder {
    pub addr: SocketAddr,
    pub routes: Arc<Mutex<HashMap<String, Reply>>>,
    pub hits: Arc<Mutex<HashMap<String, usize>>>,
}

impl Responder {
    pub fn start() -> Responder {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let routes: Arc<Mutex<HashMap<String, Reply>>> = Arc::default();
        let hits: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
        let (r, h) = (Arc::clone(&routes), Arc::clone(&hits));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let (r, h) = (Arc::clone(&r), Arc::clone(&h));
                let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                    serve_one(stream, &r, &h)
                });
            }
        });
        Responder { addr, routes, hits }
    }

    /// The responder URL of `path` (`/good`).
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    pub fn set(&self, path: &str, reply: Reply) {
        self.routes.lock().unwrap().insert(path.to_string(), reply);
    }

    pub fn hits(&self, path: &str) -> usize {
        self.hits.lock().unwrap().get(path).copied().unwrap_or(0)
    }
}

fn serve_one(mut s: TcpStream, routes: &Mutex<HashMap<String, Reply>>, hits: &Mutex<HashMap<String, usize>>) {
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let path = head.split(' ').nth(1).unwrap_or("/").to_string();
    let length: usize = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().parse().unwrap())
        })
        .unwrap_or(0);
    while buf.len() < head_end + length {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    *hits.lock().unwrap().entry(path.clone()).or_default() += 1;
    let reply = routes.lock().unwrap().get(&path).cloned();
    match reply {
        Some(Reply::Raw(bytes)) => {
            let _ = s.write_all(&bytes);
        }
        Some(Reply::Hang) => std::thread::sleep(Duration::from_secs(30)),
        None => {
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
        }
    }
}
