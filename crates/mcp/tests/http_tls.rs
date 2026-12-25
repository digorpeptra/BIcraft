//! TLS served by `bicraft-cli serve` itself (`HttpConfig::tls`): requests over TLS, plain HTTP
//! refused on the TLS port, certificate-bound tokens checked against the client certificate of
//! the server's own handshake, a stalled handshake that times out without holding up other
//! connections, certificate files replaced while the server runs, TLS on the metrics port,
//! client certificates their CA revoked (`--tls-client-crl`), and client certificates checked by
//! OCSP (`--tls-client-ocsp`). Certificates: `testdata/tls` (see its SOURCE.txt), and for OCSP a
//! test PKI made at run time (testsupport/ocsp_pki.rs).

#[path = "../../../testsupport/ocsp_pki.rs"]
mod ocsp_pki;

use crate::idp;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::tempdir::TempDir;
use bicraft_auth::tokens::{self, entry_json};
use bicraft_auth::{Alg, AuthConfig, Authenticator, Cidr, Grant, IssuerConfig, ProxyConfig, Secret};
use bicraft_http::TlsAcceptor;
use bicraft_mcp::http::HTTP_PROTOCOL_VERSION;
use bicraft_mcp::{HttpConfig, HttpServer};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use serde_json::json;

const ISSUER: &str = "https://issuer.example";
const HMAC_SECRET: &[u8] = b"tls-test-hmac-secret-0123456789abcdef";
/// The handshake deadline of these tests' servers: long enough for another client to be served
/// while a stalled handshake waits.
const HANDSHAKE: Duration = Duration::from_secs(5);

fn testdata(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/tls")
        .join(name)
}

fn pem(name: &str) -> Vec<u8> {
    std::fs::read(testdata(name)).unwrap()
}

fn leaf(name: &str) -> CertificateDer<'static> {
    CertificateDer::pem_slice_iter(&pem(name))
        .next()
        .unwrap()
        .unwrap()
}

struct Fixture {
    _dir: TempDir,
    server: HttpServer,
    token: String,
}

/// A TLS server asking for client certificates, with an API token, an HMAC OIDC issuer and a
/// trusted proxy on loopback (whose certificate header must be ignored on TLS).
fn fixture(name: &str) -> Fixture {
    fixture_with(name, HttpConfig::default())
}

fn fixture_with(name: &str, base: HttpConfig) -> Fixture {
    let dir = TempDir::new(name);
    std::fs::create_dir_all(dir.path().join("a")).unwrap();
    let token = tokens::generate().unwrap();
    let mut auth = AuthConfig {
        proxy: Some(ProxyConfig::new(vec![Cidr::parse("127.0.0.0/8").unwrap()])),
        tls_client_certs: true,
        ..AuthConfig::default()
    };
    let doc = json!([entry_json("ci", &tokens::hash_token(&token).unwrap(), &[], &[])]);
    auth.add_tokens(tokens::parse(&doc).unwrap()).unwrap();
    let mut issuer = IssuerConfig::new(ISSUER);
    issuer.algorithms = vec![Alg::parse("HS256").unwrap()];
    issuer.hmac_secret = Some(Secret(HMAC_SECRET.to_vec()));
    auth.issuers.push(issuer);
    auth.acl.grants.push(Grant::parse_text("*=*").unwrap());
    let tls = TlsAcceptor::from_pem(&pem("server.pem"), &pem("server.key"), Some(&pem("ca.pem")), &[])
        .unwrap()
        .handshake_timeout(HANDSHAKE);
    let config = HttpConfig {
        auth: Some(Arc::new(Authenticator::new(auth).unwrap())),
        tls: Some(tls),
        ..base
    };
    let server = HttpServer::start("127.0.0.1:0".parse().unwrap(), dir.path(), config).unwrap();
    Fixture {
        _dir: dir,
        server,
        token,
    }
}

/// The client configuration: trusts the test CA, presents `cert` (`client-a`, `client-b`) or none.
fn client_config(cert: Option<&str>) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(leaf("ca.pem")).unwrap();
    let builder =
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots);
    let config = match cert {
        None => builder.with_no_client_auth(),
        Some(name) => builder
            .with_client_auth_cert(
                vec![leaf(&format!("{name}.pem"))],
                PrivateKeyDer::from_pem_slice(&pem(&format!("{name}.key"))).unwrap(),
            )
            .unwrap(),
    };
    Arc::new(config)
}

/// A `tools/list` request to workspace `a` with extra headers.
fn list_bytes(extra: &[(&str, &str)]) -> Vec<u8> {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {"_meta": {
        "io.modelcontextprotocol/protocolVersion": HTTP_PROTOCOL_VERSION,
        "io.modelcontextprotocol/clientCapabilities": {}}}})
    .to_string();
    let mut req = format!(
        "POST /w/a/mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n\
         Accept: application/json\r\nMCP-Protocol-Version: {HTTP_PROTOCOL_VERSION}\r\n\
         Mcp-Method: tools/list\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (n, v) in extra {
        req.push_str(&format!("{n}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(&body);
    req.into_bytes()
}

/// Sends `request` over TLS with client certificate `cert`; the response's status line and body
/// (status 0: no response).
fn tls_request(addr: SocketAddr, cert: Option<&str>, request: &[u8]) -> (u16, String) {
    let tcp = TcpStream::connect(addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let conn = rustls::ClientConnection::new(client_config(cert), ServerName::try_from("localhost").unwrap())
        .unwrap();
    let mut s = rustls::StreamOwned::new(conn, tcp);
    // a server that refused the client certificate may already have closed: no answer
    if s.write_all(request).and_then(|()| s.flush()).is_err() {
        return (0, String::new());
    }
    let mut out = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&chunk[..n]),
        }
    }
    let text = String::from_utf8_lossy(&out).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (status, body.to_string())
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

#[test]
fn requests_are_answered_over_tls() {
    let f = fixture("mcptls-answer");
    let addr = f.server.addr();
    assert!(f.server.url("a").starts_with("https://"));
    let auth = bearer(&f.token);
    let (status, body) = tls_request(addr, None, &list_bytes(&[("Authorization", &auth)]));
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("\"tools\""), "{body}");
    // a client certificate does not change what an API token may do
    let (status, body) = tls_request(addr, Some("client-a"), &list_bytes(&[("Authorization", &auth)]));
    assert_eq!(status, 200, "{body}");
    // a tool call, watched for the client going away on a second handle of the TLS connection,
    // is not taken for a cancelled one
    let call = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
        "name": "list_commands", "arguments": {}, "_meta": {
        "io.modelcontextprotocol/protocolVersion": HTTP_PROTOCOL_VERSION,
        "io.modelcontextprotocol/clientCapabilities": {}}}})
    .to_string();
    let request = format!(
        "POST /w/a/mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nAccept: application/json\r\n\
         MCP-Protocol-Version: {HTTP_PROTOCOL_VERSION}\r\nMcp-Method: tools/call\r\nMcp-Name: list_commands\r\n\
         Authorization: {auth}\r\nContent-Length: {}\r\n\r\n{call}",
        call.len()
    );
    let (status, body) = tls_request(addr, None, request.as_bytes());
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("\"isError\":false"), "{body}");
}

#[test]
fn plain_http_is_refused_on_a_tls_port() {
    let f = fixture("mcptls-plain");
    let addr = f.server.addr();
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(&list_bytes(&[("Authorization", &bearer(&f.token))]))
        .unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    assert!(
        !out.starts_with(b"HTTP/"),
        "plain HTTP answered: {}",
        String::from_utf8_lossy(&out)
    );
    // the server still serves TLS clients
    let auth = bearer(&f.token);
    let (status, _) = tls_request(addr, None, &list_bytes(&[("Authorization", &auth)]));
    assert_eq!(status, 200);
}

/// `metrics_tls` (`--metrics-tls`): the metrics listener speaks TLS with the server's acceptor,
/// answers `/metrics` over it and refuses plain HTTP; it needs the server's TLS.
#[test]
fn metrics_over_tls_answer_and_refuse_plain_http() {
    let dir = TempDir::new("mcptls-metrics");
    std::fs::create_dir_all(dir.path().join("a")).unwrap();
    let tls = || {
        TlsAcceptor::from_pem(&pem("server.pem"), &pem("server.key"), Some(&pem("ca.pem")), &[])
            .unwrap()
            .handshake_timeout(HANDSHAKE)
    };
    let config = |tls: Option<TlsAcceptor>| HttpConfig {
        metrics_listen: Some("127.0.0.1:0".parse().unwrap()),
        metrics_tls: true,
        tls,
        ..HttpConfig::default()
    };
    let refused = HttpServer::start("127.0.0.1:0".parse().unwrap(), dir.path(), config(None));
    assert!(
        refused.is_err(),
        "TLS on the metrics port without the server's TLS"
    );
    let server = HttpServer::start("127.0.0.1:0".parse().unwrap(), dir.path(), config(Some(tls()))).unwrap();
    let addr = server.metrics_addr().unwrap();
    let scrape = b"GET /metrics HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    let (status, body) = tls_request(addr, None, scrape);
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("bicraft_draining"), "{body}");
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(scrape).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    assert!(
        !out.starts_with(b"HTTP/"),
        "plain HTTP answered: {}",
        String::from_utf8_lossy(&out)
    );
}

#[test]
fn bound_tokens_need_the_matching_client_certificate() {
    let f = fixture("mcptls-bound");
    let addr = f.server.addr();
    let thumb = bicraft_auth::binding::thumbprint(leaf("client-a.pem").as_ref());
    let x5t = bicraft_auth::b64::encode(&thumb);
    let now = idp::now();
    let claims = json!({"iss": ISSUER, "sub": "user-1", "aud": "https://127.0.0.1/w/a/mcp",
        "exp": now + 600, "iat": now, "nbf": now - 5, "cnf": {"x5t#S256": x5t}});
    let auth = bearer(&idp::hmac_token(HMAC_SECRET, &claims));
    let request = list_bytes(&[("Authorization", &auth)]);
    let (status, body) = tls_request(addr, Some("client-a"), &request);
    assert_eq!(status, 200, "{body}");
    let (status, body) = tls_request(addr, Some("client-b"), &request);
    assert_eq!(status, 401, "{body}");
    let (status, body) = tls_request(addr, None, &request);
    assert_eq!(status, 401, "{body}");
    // on TLS the proxy's certificate header is ignored, even from a trusted address
    let with_header = list_bytes(&[("Authorization", &auth), ("X-Client-Cert-S256", &x5t)]);
    let (status, body) = tls_request(addr, None, &with_header);
    assert_eq!(status, 401, "{body}");
}

#[test]
fn a_stalled_handshake_times_out_without_holding_up_others() {
    let f = fixture("mcptls-stall");
    let addr = f.server.addr();
    // connects and never says a word
    let mut stalled = TcpStream::connect(addr).unwrap();
    let started = Instant::now();
    // meanwhile another client is served, while the stalled handshake still waits
    let auth = bearer(&f.token);
    let (status, _) = tls_request(addr, None, &list_bytes(&[("Authorization", &auth)]));
    assert_eq!(status, 200);
    let mut buf = [0u8; 64];
    stalled.set_nonblocking(true).unwrap();
    let still_open = matches!(stalled.read(&mut buf), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock);
    assert!(
        still_open,
        "the other client was served only after the stalled handshake ended"
    );
    stalled.set_nonblocking(false).unwrap();
    stalled.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    // the stalled connection is closed once the handshake deadline passes
    match stalled.read(&mut buf) {
        Ok(0) => {}
        Ok(n) => panic!("{n} bytes on a connection that never sent a ClientHello"),
        Err(e) => assert!(
            !matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ),
            "the stalled connection stayed open: {e}"
        ),
    }
    assert!(started.elapsed() < Duration::from_secs(30));
}

/// A request in one TLS record sent a byte at a time ends at the head's deadline, as one over plain
/// TCP does: each byte is progress to the socket, and none to the request.
#[test]
fn a_record_that_dribbles_in_ends_at_the_deadline() {
    let mut config = HttpConfig::default();
    config.head_limits.head_deadline = Duration::from_secs(2);
    let f = fixture_with("mcptls-dribble", config);
    let mut tcp = TcpStream::connect(f.server.addr()).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut tls =
        rustls::ClientConnection::new(client_config(None), ServerName::try_from("localhost").unwrap())
            .unwrap();
    while tls.is_handshaking() {
        tls.complete_io(&mut tcp).unwrap();
    }
    tls.writer()
        .write_all(&list_bytes(&[("X-Padding", &"a".repeat(200))]))
        .unwrap();
    let mut record = Vec::new();
    while tls.wants_write() {
        tls.write_tls(&mut record).unwrap();
    }
    // the session tickets the server sends after the handshake are no answer
    tcp.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    while tcp.read(&mut [0u8; 4096]).is_ok_and(|n| n > 0) {}
    tcp.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    let started = Instant::now();
    let mut answered = false;
    for byte in &record {
        // the deadline of a head is 2 s; the record would take a minute
        let sent = tcp.write_all(std::slice::from_ref(byte)).is_ok();
        let mut buf = [0u8; 64];
        answered = !sent
            || !matches!(tcp.read(&mut buf), Err(e) if matches!(e.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut));
        if answered || started.elapsed() > Duration::from_secs(20) {
            break;
        }
    }
    assert!(answered, "still open after {:?}", started.elapsed());
}

#[test]
fn unreadable_or_mismatched_files_are_refused_by_name() {
    let (cert, key, ca) = (testdata("server.pem"), testdata("server.key"), testdata("ca.pem"));
    assert!(TlsAcceptor::from_pem_files(&cert, &key, Some(&ca), &[]).is_ok());
    // another certificate's key
    let other_key = testdata("client-a.key");
    let e = TlsAcceptor::from_pem_files(&cert, &other_key, None, &[]).unwrap_err();
    assert!(e.contains("client-a.key"), "{e}");
    // a missing file, a key given as the certificate, a key given as the CA bundle
    let missing = testdata("missing.pem");
    let e = TlsAcceptor::from_pem_files(&missing, &key, None, &[]).unwrap_err();
    assert!(e.contains("missing.pem"), "{e}");
    let e = TlsAcceptor::from_pem_files(&key, &key, None, &[]).unwrap_err();
    assert!(e.contains("server.key"), "{e}");
    let e = TlsAcceptor::from_pem_files(&cert, &key, Some(&key), &[]).unwrap_err();
    assert!(e.contains("server.key"), "{e}");
}

/// Accepts any server certificate (the reload tests serve a client certificate as the second
/// one), still checking the handshake signatures.
#[derive(Debug)]
struct AnyServerCert(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnyServerCert {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// A TLS connection whose handshake is done, and the leaf certificate the server presented.
fn connect_any(addr: SocketAddr) -> (rustls::StreamOwned<rustls::ClientConnection, TcpStream>, Vec<u8>) {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyServerCert(provider)))
        .with_no_client_auth();
    let mut tcp = TcpStream::connect(addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let mut conn =
        rustls::ClientConnection::new(Arc::new(config), ServerName::try_from("localhost").unwrap()).unwrap();
    while conn.is_handshaking() {
        conn.complete_io(&mut tcp).unwrap();
    }
    let leaf = conn.peer_certificates().unwrap()[0].as_ref().to_vec();
    (rustls::StreamOwned::new(conn, tcp), leaf)
}

/// Replaces `to` with `from`'s bytes in one step, as a Secret update or a renewal does.
fn replace(from: &str, to: &std::path::Path) {
    let tmp = to.with_extension("new");
    std::fs::write(&tmp, pem(from)).unwrap();
    std::fs::rename(&tmp, to).unwrap();
}

/// A TLS server on the certificate files `cert.pem` and `key.pem` of a fresh folder (first
/// `server.pem` and `server.key`), polled every 50 ms, with its log lines.
fn reload_fixture(name: &str) -> (TempDir, HttpServer, Arc<std::sync::Mutex<Vec<String>>>) {
    let dir = TempDir::new(name);
    std::fs::create_dir_all(dir.path().join("a")).unwrap();
    let (cert, key) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
    replace("server.pem", &cert);
    replace("server.key", &key);
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&lines);
    let config = HttpConfig {
        tls: Some(TlsAcceptor::from_pem_files(&cert, &key, None, &[]).unwrap()),
        tokens_poll: Some(Duration::from_millis(50)),
        log_sink: Some(bicraft_mcp::LogSink(Arc::new(move |l: &str| {
            sink.lock().unwrap().push(l.to_string())
        }))),
        ..HttpConfig::default()
    };
    let server = HttpServer::start("127.0.0.1:0".parse().unwrap(), dir.path(), config).unwrap();
    (dir, server, lines)
}

/// Waits up to 10 s for `ok`.
fn until(what: &str, lines: &std::sync::Mutex<Vec<String>>, ok: &dyn Fn() -> bool) {
    for _ in 0..400 {
        if ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("{what}: {:?}", lines.lock().unwrap());
}

#[test]
fn a_replaced_certificate_serves_new_connections_without_a_restart() {
    let (dir, server, lines) = reload_fixture("mcptls-reload");
    let addr = server.addr();
    let (a, b) = (
        leaf("server.pem").as_ref().to_vec(),
        leaf("client-a.pem").as_ref().to_vec(),
    );
    let (mut open, first) = connect_any(addr);
    assert_eq!(first, a);
    replace("client-a.key", &dir.path().join("key.pem"));
    replace("client-a.pem", &dir.path().join("cert.pem"));
    until("a new connection sees the new certificate", &lines, &|| {
        connect_any(addr).1 == b
    });
    // the server logs the reload just after it swaps the certificate, so wait for the line too
    until("the reload is logged", &lines, &|| {
        lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("certificate files changed"))
    });
    // the connection opened before keeps its own session
    open.write_all(&list_bytes(&[])).unwrap();
    open.flush().unwrap();
    let mut head = [0u8; 12];
    open.read_exact(&mut head).unwrap();
    assert_eq!(&head, b"HTTP/1.1 200", "{}", String::from_utf8_lossy(&head));
}

#[test]
fn a_mismatched_replacement_keeps_the_certificate_and_is_logged() {
    let (dir, server, lines) = reload_fixture("mcptls-reload-bad");
    let addr = server.addr();
    let (a, b) = (
        leaf("server.pem").as_ref().to_vec(),
        leaf("client-a.pem").as_ref().to_vec(),
    );
    // another certificate, the old key
    replace("client-a.pem", &dir.path().join("cert.pem"));
    until("the bad pair is logged", &lines, &|| {
        lines.lock().unwrap().iter().any(|l| l.contains("not reloaded"))
    });
    assert!(
        lines.lock().unwrap().iter().any(|l| l.contains("does not match")),
        "{:?}",
        lines.lock().unwrap()
    );
    assert_eq!(connect_any(addr).1, a, "the previous certificate stays");
    // the matching key arrives: the pair now applies
    replace("client-a.key", &dir.path().join("key.pem"));
    until("the completed pair applies", &lines, &|| connect_any(addr).1 == b);
}

/// `--tls-client-crl`: a client certificate the CA's revocation list revokes fails the
/// handshake, one it does not revoke gets in, and a new list (PEM first, then DER) replacing
/// the file applies to new connections without a restart.
#[test]
fn a_revoked_client_certificate_fails_the_handshake_until_the_list_changes() {
    let dir = TempDir::new("mcptls-crl");
    std::fs::create_dir_all(dir.path().join("a")).unwrap();
    let crl = dir.path().join("ca.crl");
    replace("crl/revokes-a.pem", &crl);
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&lines);
    let tls = TlsAcceptor::from_pem_files(
        &testdata("server.pem"),
        &testdata("server.key"),
        Some(&testdata("crl/ca.pem")),
        std::slice::from_ref(&crl),
    )
    .unwrap()
    .handshake_timeout(HANDSHAKE);
    let config = HttpConfig {
        tls: Some(tls),
        tokens_poll: Some(Duration::from_millis(50)),
        log_sink: Some(bicraft_mcp::LogSink(Arc::new(move |l: &str| {
            sink.lock().unwrap().push(l.to_string())
        }))),
        ..HttpConfig::default()
    };
    let server = HttpServer::start("127.0.0.1:0".parse().unwrap(), dir.path(), config).unwrap();
    let addr = server.addr();
    let (status, body) = tls_request(addr, Some("crl/client-a"), &list_bytes(&[]));
    assert_eq!(status, 0, "a revoked certificate was served: {body}");
    let (status, body) = tls_request(addr, Some("crl/client-b"), &list_bytes(&[]));
    assert_eq!(status, 200, "{body}");
    // the CA publishes a list that no longer revokes client-a
    replace("crl/revokes-none.der", &crl);
    until("client-a gets in under the new list", &lines, &|| {
        tls_request(addr, Some("crl/client-a"), &list_bytes(&[])).0 == 200
    });
    // a broken list keeps the previous one, and says which file is wrong
    std::fs::write(&crl, b"not a revocation list").unwrap();
    until("the broken list is logged", &lines, &|| {
        lines.lock().unwrap().iter().any(|l| l.contains("not reloaded"))
    });
    assert!(
        lines.lock().unwrap().iter().any(|l| l.contains("ca.crl")),
        "{:?}",
        lines.lock().unwrap()
    );
    assert_eq!(tls_request(addr, Some("crl/client-a"), &list_bytes(&[])).0, 200);
}

#[test]
fn a_revocation_list_needs_a_client_ca_and_must_parse() {
    let (cert, key) = (testdata("server.pem"), testdata("server.key"));
    let ca = testdata("crl/ca.pem");
    let crl = testdata("crl/revokes-a.pem");
    let e = TlsAcceptor::from_pem_files(&cert, &key, None, std::slice::from_ref(&crl)).unwrap_err();
    assert!(e.contains("revokes-a.pem") && e.contains("client CA"), "{e}");
    // a certificate given as the list, by name
    let e = TlsAcceptor::from_pem_files(&cert, &key, Some(&ca), &[crl.clone(), ca.clone()]).unwrap_err();
    assert!(e.contains("ca.pem") && e.contains("revocation list"), "{e}");
}

/// A server on `tls` without authentication (loopback), with a metrics listener speaking TLS
/// when `metrics_tls`.
fn plain_fixture(name: &str, tls: TlsAcceptor, metrics_tls: bool) -> (TempDir, HttpServer) {
    let dir = TempDir::new(name);
    std::fs::create_dir_all(dir.path().join("a")).unwrap();
    let config = HttpConfig {
        tls: Some(tls.handshake_timeout(HANDSHAKE)),
        metrics_listen: Some("127.0.0.1:0".parse().unwrap()),
        metrics_tls,
        ..HttpConfig::default()
    };
    let server = HttpServer::start("127.0.0.1:0".parse().unwrap(), dir.path(), config).unwrap();
    (dir, server)
}

fn get(path: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").into_bytes()
}

/// `--tls-require-client-cert`: a client presenting no certificate, or one another CA signed,
/// fails the handshake; one the client CA signed gets in. Without it, a client without a
/// certificate still gets in. It needs a client CA.
#[test]
fn a_required_client_certificate_refuses_clients_without_one() {
    let acceptor =
        || TlsAcceptor::from_pem(&pem("server.pem"), &pem("server.key"), Some(&pem("ca.pem")), &[]).unwrap();
    let required = acceptor().require_client_certs().unwrap();
    assert!(required.requires_client_certs());
    let (_dir, server) = plain_fixture("mcptls-required", required, false);
    let addr = server.addr();
    let (status, body) = tls_request(addr, None, &list_bytes(&[]));
    assert_eq!(status, 0, "a client without a certificate was served: {body}");
    let (status, body) = tls_request(addr, Some("crl/client-a"), &list_bytes(&[]));
    assert_eq!(status, 0, "a certificate of another CA was served: {body}");
    let (status, body) = tls_request(addr, Some("client-a"), &list_bytes(&[]));
    assert_eq!(status, 200, "{body}");
    // without the flag the certificate stays optional
    let (_dir2, optional) = plain_fixture("mcptls-optional", acceptor(), false);
    let (status, body) = tls_request(optional.addr(), None, &list_bytes(&[]));
    assert_eq!(status, 200, "{body}");
    // no client CA: nothing to require a certificate from
    let e = TlsAcceptor::from_pem(&pem("server.pem"), &pem("server.key"), None, &[])
        .unwrap()
        .require_client_certs()
        .unwrap_err();
    assert!(e.contains("client CA"), "{e}");
}

/// With a client certificate required on the MCP port, the probes answer on the metrics
/// listener without one, over TLS (`metrics_tls`) or plain HTTP, while the MCP port refuses a
/// probe that presents none.
#[test]
fn probes_answer_on_the_metrics_port_without_a_client_certificate() {
    let required = || {
        TlsAcceptor::from_pem(&pem("server.pem"), &pem("server.key"), Some(&pem("ca.pem")), &[])
            .unwrap()
            .require_client_certs()
            .unwrap()
    };
    let (_dir, server) = plain_fixture("mcptls-probes-tls", required(), true);
    let metrics = server.metrics_addr().unwrap();
    for path in ["/healthz", "/readyz"] {
        let (status, body) = tls_request(metrics, None, &get(path));
        assert_eq!((status, body.as_str()), (200, "ok\n"), "{path}");
        assert_eq!(
            tls_request(server.addr(), None, &get(path)).0,
            0,
            "{path} on the MCP port"
        );
    }
    let (status, body) = tls_request(metrics, None, &get("/metrics"));
    assert_eq!(status, 200, "{body}");
    // a certificate presented on the metrics port is still verified
    assert_eq!(tls_request(metrics, Some("crl/client-a"), &get("/healthz")).0, 0);
    // a plain HTTP metrics listener answers them too
    let (_dir2, plain) = plain_fixture("mcptls-probes-plain", required(), false);
    let mut s = TcpStream::connect(plain.metrics_addr().unwrap()).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(&get("/readyz")).unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    assert!(
        out.starts_with(b"HTTP/1.1 200"),
        "{}",
        String::from_utf8_lossy(&out)
    );
}

/// A required client certificate survives the files' reload: the CA's new revocation list
/// applies, and a client without a certificate stays refused.
#[test]
fn a_required_client_certificate_stays_required_across_reloads() {
    let dir = TempDir::new("mcptls-required-reload");
    std::fs::create_dir_all(dir.path().join("a")).unwrap();
    let crl = dir.path().join("ca.crl");
    replace("crl/revokes-a.pem", &crl);
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&lines);
    let tls = TlsAcceptor::from_pem_files(
        &testdata("server.pem"),
        &testdata("server.key"),
        Some(&testdata("crl/ca.pem")),
        std::slice::from_ref(&crl),
    )
    .unwrap()
    .require_client_certs()
    .unwrap()
    .handshake_timeout(HANDSHAKE);
    let config = HttpConfig {
        tls: Some(tls),
        tokens_poll: Some(Duration::from_millis(50)),
        log_sink: Some(bicraft_mcp::LogSink(Arc::new(move |l: &str| {
            sink.lock().unwrap().push(l.to_string())
        }))),
        ..HttpConfig::default()
    };
    let server = HttpServer::start("127.0.0.1:0".parse().unwrap(), dir.path(), config).unwrap();
    let addr = server.addr();
    assert_eq!(tls_request(addr, Some("crl/client-a"), &list_bytes(&[])).0, 0);
    replace("crl/revokes-none.der", &crl);
    until("client-a gets in under the new list", &lines, &|| {
        tls_request(addr, Some("crl/client-a"), &list_bytes(&[])).0 == 200
    });
    let (status, body) = tls_request(addr, None, &list_bytes(&[]));
    assert_eq!(
        status, 0,
        "a client without a certificate was served after the reload: {body}"
    );
}

/// `--tls-client-ocsp`: the responder a client certificate names decides the handshake of the MCP
/// port (good: served; revoked: no answer), and under `require` a certificate naming none is
/// refused. Under `prefer` with a revocation list that does not cover the certificates (another
/// CA's), a good answer lets the client in, and a certificate naming no responder falls back to
/// the lists, which refuse it.
#[test]
fn client_certificates_are_checked_by_ocsp() {
    use ocsp_pki::{Answer, Key, Responder, Spec, Status, answer, ok};
    let (ca, ca_der) = ocsp_pki::ca();
    let responder = Responder::start();
    responder.set("/good", ok(&answer(&Answer::by_ca(Status::Good, 1001, &ca))));
    responder.set(
        "/revoked",
        ok(&answer(&Answer::by_ca(Status::Revoked, 1002, &ca))),
    );
    let client = |serial: u64, path: Option<&str>| {
        let key = Key::new();
        let url = path.map(|p| responder.url(p));
        let der = ocsp_pki::cert(&Spec::client(serial, "client", &key, &ca, url.as_deref()));
        (der, key)
    };
    let tls = TlsAcceptor::from_pem(
        &pem("server.pem"),
        &pem("server.key"),
        Some(&ocsp_pki::pem("CERTIFICATE", &ca_der)),
        &[],
    )
    .unwrap()
    .client_ocsp(bicraft_http::OcspMode::Require)
    .unwrap();
    let (_dir, server) = plain_fixture("mcptls-ocsp", tls, false);
    let addr = server.addr();
    let request_to = |addr: SocketAddr, (der, key): &(Vec<u8>, Key)| {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(leaf("ca.pem")).unwrap();
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_client_auth_cert(
            vec![CertificateDer::from(der.clone())],
            PrivateKeyDer::Pkcs8(key.pkcs8.clone().into()),
        )
        .unwrap();
        let tcp = TcpStream::connect(addr).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let conn =
            rustls::ClientConnection::new(Arc::new(config), ServerName::try_from("localhost").unwrap())
                .unwrap();
        let mut s = rustls::StreamOwned::new(conn, tcp);
        if s.write_all(&list_bytes(&[])).and_then(|()| s.flush()).is_err() {
            return 0;
        }
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        let text = String::from_utf8_lossy(&out).into_owned();
        text.split(' ')
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or(0u16)
    };
    let request = |c: &(Vec<u8>, Key)| request_to(addr, c);
    let good = client(1001, Some("/good"));
    assert_eq!(request(&good), 200);
    assert_eq!(
        request(&client(1002, Some("/revoked"))),
        0,
        "a revoked certificate was served"
    );
    assert_eq!(
        request(&client(1003, None)),
        0,
        "a certificate naming no responder was served"
    );
    // the second connection of the good certificate is answered from the cache
    assert_eq!(request(&good), 200);
    assert_eq!(responder.hits("/good"), 1);

    // prefer, with a list of another CA: no list covers these certificates
    let tls = TlsAcceptor::from_pem(
        &pem("server.pem"),
        &pem("server.key"),
        Some(&ocsp_pki::pem("CERTIFICATE", &ca_der)),
        &[&pem("crl/revokes-none.der")],
    )
    .unwrap()
    .client_ocsp(bicraft_http::OcspMode::Prefer)
    .unwrap();
    let (_dir2, prefer) = plain_fixture("mcptls-ocsp-prefer", tls, false);
    assert_eq!(
        request_to(prefer.addr(), &good),
        200,
        "a good answer did not stand for the lists"
    );
    assert_eq!(
        request_to(prefer.addr(), &client(1004, None)),
        0,
        "a certificate no list covers was served without an OCSP answer"
    );
}
