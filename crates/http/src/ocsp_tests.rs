// OCSP for client certificates: answers from a fake responder on loopback, checked one by one
// (`Checker`) and through the handshake (`TlsAcceptor::client_ocsp`). The test PKI is made at run
// time (testsupport/ocsp_pki.rs).

#[path = "../../../testsupport/ocsp_pki.rs"]
mod ocsp_pki;

use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ocsp_pki::{Answer, Key, Reply, Responder, Spec, Status, answer, ok};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};

use crate::ocsp::{CertStatus, Checker, OcspMode};
use crate::tls::TlsAcceptor;

/// 2026-12-13, as Unix seconds: inside every answer's window below.
const NOW: i64 = 1_797_120_000;

struct Pki {
    ca: Key,
    ca_der: Vec<u8>,
    responder: Responder,
}

fn pki() -> Pki {
    let (ca, ca_der) = ocsp_pki::ca();
    Pki {
        ca,
        ca_der,
        responder: Responder::start(),
    }
}

impl Pki {
    /// A client certificate with serial `serial` naming the responder's `path` (none: no
    /// responder), and its key.
    fn client(&self, serial: u64, path: Option<&str>) -> (Vec<u8>, Key) {
        let key = Key::new();
        let url = path.map(|p| self.responder.url(p));
        let der = ocsp_pki::cert(&Spec::client(serial, "client", &key, &self.ca, url.as_deref()));
        (der, key)
    }

    /// `path` answers `a`.
    fn serve(&self, path: &str, a: &Answer<'_>) {
        self.responder.set(path, ok(&answer(a)));
    }
}

#[test]
fn good_revoked_and_unknown_answers_give_the_status() {
    let p = pki();
    let checker = Checker::new(OcspMode::Require);
    for (serial, path, status, want) in [
        (10, "/good", Status::Good, CertStatus::Good),
        (11, "/revoked", Status::Revoked, CertStatus::Revoked),
        (12, "/unknown", Status::Unknown, CertStatus::Unknown),
    ] {
        p.serve(path, &Answer::by_ca(status, serial, &p.ca));
        let (leaf, _) = p.client(serial, Some(path));
        assert_eq!(checker.status(&leaf, &p.ca_der, NOW), Ok(want), "{path}");
    }
}

/// Answers that must not count: each is an error naming why.
#[test]
fn answers_that_cannot_be_trusted_are_refused() {
    let p = pki();
    let stranger = Key::new();
    let mut cases: Vec<(&str, Reply, &str)> = Vec::new();
    let mut a = Answer::by_ca(Status::Good, 20, &p.ca);
    a.bad_signature = true;
    cases.push(("/bad-signature", ok(&answer(&a)), "signature"));
    // signed by another key claiming to be the CA
    let mut a = Answer::by_ca(Status::Good, 20, &p.ca);
    a.signer = &stranger;
    cases.push(("/stranger", ok(&answer(&a)), "signature"));
    let mut a = Answer::by_ca(Status::Good, 20, &p.ca);
    a.next_update = Some("20200102000000Z");
    cases.push(("/expired", ok(&answer(&a)), "nextUpdate"));
    let mut a = Answer::by_ca(Status::Good, 20, &p.ca);
    a.this_update = "20980101000000Z";
    cases.push(("/future", ok(&answer(&a)), "future"));
    let mut a = Answer::by_ca(Status::Good, 20, &p.ca);
    a.nonce = Some(b"not the request's nonce");
    cases.push(("/nonce", ok(&answer(&a)), "nonce"));
    cases.push((
        "/other-serial",
        ok(&answer(&Answer::by_ca(Status::Good, 21, &p.ca))),
        "does not cover",
    ));
    cases.push(("/garbage", ok(b"garbage"), "DER"));
    cases.push(("/huge", ok(&vec![0x30; 200_000]), "64 KiB"));
    cases.push((
        "/huge-unsized",
        Reply::Raw([&b"HTTP/1.1 200 OK\r\n\r\n"[..], &[0x30; 200_000]].concat()),
        "64 KiB",
    ));
    cases.push((
        "/error",
        Reply::Raw(b"HTTP/1.1 500 Oops\r\nContent-Length: 0\r\n\r\n".to_vec()),
        "HTTP 500",
    ));
    cases.push(("/try-later", ok(&[0x30, 0x03, 0x0a, 0x01, 0x03]), "status 3"));
    for (path, reply, why) in cases {
        p.responder.set(path, reply);
        let (leaf, _) = p.client(20, Some(path));
        let e = match Checker::new(OcspMode::Require).status(&leaf, &p.ca_der, NOW) {
            Ok(status) => panic!("{path}: the answer counted ({status:?})"),
            Err(e) => e,
        };
        assert!(e.contains(why), "{path}: {e}");
    }
    // no responder named
    let (leaf, _) = p.client(22, None);
    let e = Checker::new(OcspMode::Require)
        .status(&leaf, &p.ca_der, NOW)
        .unwrap_err();
    assert!(e.contains("no http:// OCSP responder"), "{e}");
}

/// A responder certificate the CA issued for OCSP signing may sign; one without that usage may not.
#[test]
fn a_delegated_responder_signs_only_with_the_ocsp_signing_usage() {
    let p = pki();
    let delegate = Key::new();
    for (path, usages, ok_expected) in [
        ("/delegated", &[ocsp_pki::KP_OCSP_SIGNING][..], true),
        ("/not-for-ocsp", &[ocsp_pki::KP_CLIENT_AUTH][..], false),
    ] {
        let cert = ocsp_pki::cert(&Spec {
            serial: 30,
            subject: "bicraft ocsp test responder",
            usages,
            ..Spec::client(30, "", &delegate, &p.ca, None)
        });
        let mut a = Answer::by_ca(Status::Good, 31, &p.ca);
        a.responder = "bicraft ocsp test responder";
        a.signer = &delegate;
        a.certs = vec![cert];
        p.serve(path, &a);
        let (leaf, _) = p.client(31, Some(path));
        let got = Checker::new(OcspMode::Require).status(&leaf, &p.ca_der, NOW);
        if ok_expected {
            assert_eq!(got, Ok(CertStatus::Good));
        } else {
            assert!(got.unwrap_err().contains("not for OCSP signing"));
        }
    }
}

#[test]
fn answers_and_failures_are_cached() {
    let p = pki();
    p.serve("/good", &Answer::by_ca(Status::Good, 40, &p.ca));
    p.responder.set(
        "/down",
        Reply::Raw(b"HTTP/1.1 503 Down\r\nContent-Length: 0\r\n\r\n".to_vec()),
    );
    let checker = Checker::new(OcspMode::Require);
    let (good, _) = p.client(40, Some("/good"));
    let (down, _) = p.client(41, Some("/down"));
    for _ in 0..3 {
        assert_eq!(checker.status(&good, &p.ca_der, NOW), Ok(CertStatus::Good));
        assert!(checker.status(&down, &p.ca_der, NOW).is_err());
    }
    assert_eq!(p.responder.hits("/good"), 1);
    assert_eq!(p.responder.hits("/down"), 1);
    // an hour later the answer is asked for again
    assert_eq!(checker.status(&good, &p.ca_der, NOW + 3601), Ok(CertStatus::Good));
    assert_eq!(p.responder.hits("/good"), 2);
}

#[test]
fn a_responder_that_never_answers_times_out() {
    let p = pki();
    p.responder.set("/hang", Reply::Hang);
    let (leaf, _) = p.client(50, Some("/hang"));
    let mut checker = Checker::new(OcspMode::Require);
    checker.timeout = Duration::from_millis(300);
    let start = Instant::now();
    let e = checker.status(&leaf, &p.ca_der, NOW).unwrap_err();
    assert!(e.contains("in time"), "{e}");
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
}

#[test]
fn a_chunked_answer_is_read() {
    let p = pki();
    let body = answer(&Answer::by_ca(Status::Revoked, 60, &p.ca));
    let (first, second) = body.split_at(body.len() / 2);
    let mut raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
    for part in [first, second] {
        raw.extend_from_slice(format!("{:x}\r\n", part.len()).as_bytes());
        raw.extend_from_slice(part);
        raw.extend_from_slice(b"\r\n");
    }
    raw.extend_from_slice(b"0\r\n\r\n");
    p.responder.set("/chunked", Reply::Raw(raw));
    let (leaf, _) = p.client(60, Some("/chunked"));
    assert_eq!(
        Checker::new(OcspMode::Require).status(&leaf, &p.ca_der, NOW),
        Ok(CertStatus::Revoked)
    );
}

/// Whether `acceptor` completes the handshake of a client presenting `client` (DER and key).
fn accepted(acceptor: &TlsAcceptor, ca_der: &[u8], client: Option<&(Vec<u8>, Key)>) -> bool {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = {
        let acceptor = acceptor.clone();
        std::thread::spawn(move || acceptor.accept(listener.accept().unwrap().0).is_ok())
    };
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(ca_der.to_vec())).unwrap();
    let builder =
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots);
    let config = match client {
        None => builder.with_no_client_auth(),
        Some((der, key)) => builder
            .with_client_auth_cert(
                vec![CertificateDer::from(der.clone())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.pkcs8.clone())),
            )
            .unwrap(),
    };
    let mut tcp = TcpStream::connect(addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut conn =
        rustls::ClientConnection::new(Arc::new(config), ServerName::try_from("localhost").unwrap()).unwrap();
    while conn.is_handshaking() {
        if conn.complete_io(&mut tcp).is_err() {
            break;
        }
    }
    let ok = server.join().unwrap();
    drop(tcp);
    ok
}

fn acceptor(p: &Pki, mode: OcspMode) -> TlsAcceptor {
    let (cert, key) = ocsp_pki::server(&p.ca);
    let ca = ocsp_pki::pem("CERTIFICATE", &p.ca_der);
    TlsAcceptor::from_pem(&cert, &key, Some(&ca), &[])
        .unwrap()
        .client_ocsp(mode)
        .unwrap()
}

#[test]
fn the_handshake_follows_the_answer() {
    let p = pki();
    p.serve("/good", &Answer::by_ca(Status::Good, 70, &p.ca));
    p.serve("/revoked", &Answer::by_ca(Status::Revoked, 71, &p.ca));
    p.serve("/unknown", &Answer::by_ca(Status::Unknown, 72, &p.ca));
    p.responder.set("/garbage", ok(b"garbage"));
    let good = p.client(70, Some("/good"));
    let revoked = p.client(71, Some("/revoked"));
    let unknown = p.client(72, Some("/unknown"));
    let garbage = p.client(73, Some("/garbage"));
    let silent = p.client(74, None);

    let require = acceptor(&p, OcspMode::Require);
    assert!(accepted(&require, &p.ca_der, Some(&good)));
    assert!(!accepted(&require, &p.ca_der, Some(&revoked)));
    assert!(!accepted(&require, &p.ca_der, Some(&unknown)));
    assert!(!accepted(&require, &p.ca_der, Some(&garbage)));
    assert!(
        !accepted(&require, &p.ca_der, Some(&silent)),
        "no responder under require"
    );
    // the certificate stays optional: no certificate, no OCSP
    assert!(accepted(&require, &p.ca_der, None));
    // the second handshake of the good certificate is answered from the cache
    assert!(accepted(&require, &p.ca_der, Some(&good)));
    assert_eq!(p.responder.hits("/good"), 1);

    // prefer: no answer that counts falls back to the revocation lists (none here)
    let prefer = acceptor(&p, OcspMode::Prefer);
    assert!(accepted(&prefer, &p.ca_der, Some(&good)));
    assert!(!accepted(&prefer, &p.ca_der, Some(&revoked)));
    assert!(!accepted(&prefer, &p.ca_der, Some(&unknown)));
    assert!(accepted(&prefer, &p.ca_der, Some(&garbage)));
    assert!(accepted(&prefer, &p.ca_der, Some(&silent)));

    // off: the responder is not asked
    let off = acceptor(&p, OcspMode::Off);
    assert!(accepted(&off, &p.ca_der, Some(&revoked)));
    assert_eq!(p.responder.hits("/revoked"), 2);
}

#[test]
fn ocsp_needs_a_client_ca_and_survives_a_reload() {
    let p = pki();
    let (cert, key) = ocsp_pki::server(&p.ca);
    let e = TlsAcceptor::from_pem(&cert, &key, None, &[])
        .unwrap()
        .client_ocsp(OcspMode::Prefer)
        .unwrap_err();
    assert!(e.contains("client CA"), "{e}");
    assert!(
        TlsAcceptor::from_pem(&cert, &key, None, &[])
            .unwrap()
            .client_ocsp(OcspMode::Off)
            .is_ok()
    );

    let dir = std::env::temp_dir().join(format!("bicraft-ocsp-reload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ca = ocsp_pki::pem("CERTIFICATE", &p.ca_der);
    let files = [("cert.pem", &cert), ("key.pem", &key), ("ca.pem", &ca)];
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let acceptor = TlsAcceptor::from_pem_files(
        &dir.join("cert.pem"),
        &dir.join("key.pem"),
        Some(&dir.join("ca.pem")),
        &[],
    )
    .unwrap()
    .client_ocsp(OcspMode::Require)
    .unwrap();
    p.serve("/revoked", &Answer::by_ca(Status::Revoked, 80, &p.ca));
    let revoked = p.client(80, Some("/revoked"));
    assert!(!accepted(&acceptor, &p.ca_der, Some(&revoked)));
    // the CA file changes (the same CA, written again): the new configuration checks OCSP too
    std::fs::write(dir.join("ca.pem"), [ca.as_slice(), b"\n"].concat()).unwrap();
    assert_eq!(acceptor.reload(), Ok(true));
    assert!(!accepted(&acceptor, &p.ca_der, Some(&revoked)));
    let _ = std::fs::remove_dir_all(&dir);
}
