//! A small HTTPS server on loopback whose certificate, for `localhost`, is signed by an authority of
//! the tests' own (`ocsp_pki.rs`): what a private authority's server is to a client. It answers one
//! request per connection. Needs `rustls` and `aws-lc-rs`.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};

use super::ocsp_pki as pki;

pub struct TlsServer {
    /// `https://localhost:PORT`.
    pub url: String,
    /// The authority's certificate, as PEM.
    pub ca_pem: Vec<u8>,
    /// Requests received, so after a handshake the client accepted.
    pub requests: Arc<AtomicUsize>,
}

impl TlsServer {
    /// Serves `answer(url of the server, request)`: a status and a JSON body.
    pub fn start(answer: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static) -> TlsServer {
        let (ca, ca_der) = pki::ca();
        let (chain, key) = pki::server(&ca);
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from_pem_slice(&chain).unwrap()],
                PrivateKeyDer::from_pem_slice(&key).unwrap(),
            )
            .unwrap();
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://localhost:{}", listener.local_addr().unwrap().port());
        let requests = Arc::new(AtomicUsize::new(0));
        let (seen, base, answer) = (Arc::clone(&requests), url.clone(), Arc::new(answer));
        std::thread::spawn(move || {
            for tcp in listener.incoming().flatten() {
                let (config, seen, base, answer) = (
                    Arc::clone(&config),
                    Arc::clone(&seen),
                    base.clone(),
                    Arc::clone(&answer),
                );
                let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                    let _ = tcp.set_read_timeout(Some(Duration::from_secs(10)));
                    let Ok(conn) = rustls::ServerConnection::new(config) else {
                        return;
                    };
                    let mut tls = rustls::StreamOwned::new(conn, tcp);
                    let Some(request) = read_request(&mut tls) else {
                        return;
                    };
                    seen.fetch_add(1, Ordering::SeqCst);
                    let (status, body) = answer(&base, &request);
                    let head = format!(
                        "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = tls.write_all(head.as_bytes());
                    let _ = tls.write_all(body.as_bytes());
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                });
            }
        });
        TlsServer {
            url,
            ca_pem: pki::pem("CERTIFICATE", &ca_der),
            requests,
        }
    }
}

/// The head and the body of a request; `None` when the client refused the certificate.
fn read_request(tls: &mut impl Read) -> Option<String> {
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = tls.read(&mut buf).ok().filter(|n| *n > 0)?;
        got.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&got);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let want = head
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
            .map_or(0, |(_, v)| v.trim().parse().unwrap_or(0));
        if body.len() >= want {
            return Some(text.into_owned());
        }
    }
}
