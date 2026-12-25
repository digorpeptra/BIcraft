//! An issuer whose certificate a private authority signed (`ca_file`, gap G434), over TLS on loopback:
//! its keys and its introspection endpoint.

#[path = "../../../testsupport/idp.rs"]
mod idp;
#[path = "../../../testsupport/ocsp_pki.rs"]
mod ocsp_pki;
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
#[path = "../../../testsupport/tls_server.rs"]
mod tls_server;

use std::sync::atomic::Ordering;

use bicraft_auth::{AuthConfig, Authenticator, Denial};
use idp::{Key, now};
use serde_json::{Value, json};
use tempdir::TempDir;
use tls_server::TlsServer;

/// An issuer over TLS: its discovery, the public half of `key`, an introspection endpoint.
fn issuer(key: &Key) -> TlsServer {
    let jwk = key.jwk();
    TlsServer::start(move |base, request| {
        let path = request.split(' ').nth(1).unwrap_or_default();
        let body = match path {
            "/.well-known/openid-configuration" => {
                json!({"issuer": base, "jwks_uri": format!("{base}/jwks")})
            }
            "/jwks" => json!({"keys": [jwk]}),
            "/introspect" => {
                json!({"active": true, "sub": "u-2", "aud": "bicraft", "exp": now() + 600})
            }
            _ => return (404, "{}".into()),
        };
        (200, body.to_string())
    })
}

fn authenticator(server: &TlsServer, dir: &TempDir, ca_file: Option<&str>) -> Result<Authenticator, String> {
    let mut oidc = json!({"issuer": server.url, "audiences": ["bicraft"],
        "introspection": {"endpoint": format!("{}/introspect", server.url), "client_id": "bicraft",
                          "client_secret_file": "secret"}});
    if let Some(f) = ca_file {
        oidc["ca_file"] = json!(f);
    }
    let path = dir.path().join("auth.json");
    std::fs::write(dir.path().join("secret"), "s").unwrap();
    std::fs::write(
        &path,
        json!({"oidc": [oidc], "acl": [{"subject": "*", "workspaces": "*"}]}).to_string(),
    )
    .unwrap();
    AuthConfig::from_file(&path).and_then(Authenticator::new)
}

fn who(a: &Authenticator, token: &str) -> Result<String, Denial> {
    let bearer = format!("Bearer {token}");
    a.authenticate(
        "203.0.113.9".parse().unwrap(),
        |n| n.eq_ignore_ascii_case("authorization").then_some(bearer.as_str()),
        &[],
    )
    .map(|i| i.subject)
}

#[test]
fn an_issuer_of_a_private_authority_is_trusted_through_its_ca_file_only() {
    let key = Key::ec("k1");
    let server = issuer(&key);
    let dir = TempDir::new("auth-private-ca");
    std::fs::write(dir.path().join("ca.pem"), &server.ca_pem).unwrap();
    // another authority's certificate under the same name: the check stays on
    std::fs::write(dir.path().join("other.pem"), &issuer(&key).ca_pem).unwrap();
    let claims: Value = json!({"iss": server.url, "sub": "u-1", "aud": "bicraft", "exp": now() + 600});
    let jwt = key.token(&claims);

    for ca in [None, Some("other.pem")] {
        let a = authenticator(&server, &dir, ca).unwrap();
        assert_eq!(
            who(&a, &jwt),
            Err(Denial::InvalidToken("issuer keys unavailable")),
            "{ca:?}"
        );
        assert_eq!(
            who(&a, "opaque"),
            Err(Denial::InvalidToken("token introspection failed")),
            "{ca:?}"
        );
    }
    assert_eq!(
        server.requests.load(Ordering::SeqCst),
        0,
        "nothing, a secret least of all, is sent to a server that is not trusted"
    );

    let a = authenticator(&server, &dir, Some("ca.pem")).unwrap();
    assert_eq!(who(&a, &jwt).as_deref(), Ok("u-1"));
    assert_eq!(who(&a, "opaque").as_deref(), Ok("u-2"));
}

#[test]
fn a_ca_file_without_a_certificate_stops_the_start() {
    let server = issuer(&Key::ec("k1"));
    let dir = TempDir::new("auth-private-ca-bad");
    std::fs::write(dir.path().join("empty.pem"), "not a certificate").unwrap();
    for f in ["empty.pem", "missing.pem"] {
        let e = authenticator(&server, &dir, Some(f)).err().unwrap();
        assert!(e.contains("ca_file") && e.contains(f), "{e}");
    }
}
