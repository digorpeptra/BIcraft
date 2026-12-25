//! A web server whose certificate a private authority signed (`BICRAFT_WEB_CA_FILE`, gap G434),
//! over TLS on loopback.

#[path = "../../../testsupport/ocsp_pki.rs"]
mod ocsp_pki;
#[path = "../../../testsupport/tls_server.rs"]
mod tls_server;

use std::sync::atomic::Ordering;

use bicraft_webdata::Settings;
use bicraft_webdata::http::{Client, Request};
use tls_server::TlsServer;

fn server() -> TlsServer {
    TlsServer::start(|_, request| {
        (
            200,
            format!("{{\"asked\": {}}}", request.starts_with("GET /rows")),
        )
    })
}

fn get(server: &TlsServer, roots: Vec<Vec<u8>>) -> Result<String, String> {
    let client = Client::new(Settings {
        extra_roots: roots,
        ..Settings::default()
    });
    let request = Request {
        url: format!("{}/rows", server.url),
        ..Request::default()
    };
    // twice: an origin known to be a private authority's, then
    let mut out = String::new();
    for _ in 0..2 {
        let r = client.send(&request, 1 << 20, true).map_err(|e| e.message)?;
        out = String::from_utf8_lossy(&r.body).into_owned();
    }
    Ok(out)
}

#[test]
fn a_private_authority_is_trusted_when_named_and_only_that_one() {
    let (asked, other) = (server(), server());
    let der = |s: &TlsServer| Settings::roots_of(&s.ca_pem);
    let e = get(&asked, Vec::new()).unwrap_err();
    assert!(e.contains("BICRAFT_WEB_CA_FILE"), "{e}");
    // another authority of the same name: the check stays on
    let e = get(&asked, der(&other)).unwrap_err();
    assert!(e.contains("certificate"), "{e}");
    assert_eq!(
        asked.requests.load(Ordering::SeqCst),
        0,
        "refused before any request"
    );
    assert_eq!(get(&asked, der(&asked)).as_deref(), Ok("{\"asked\": true}"));
    assert_eq!(asked.requests.load(Ordering::SeqCst), 2);
}
