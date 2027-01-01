//! Signing in as a service, for what nobody attends (RFC 6749 §4.4, client credentials; Microsoft Learn, *OAuth 2.0
//! client credentials flow on the Microsoft identity platform* and *application authentication certificate
//! credentials*): an application of the organization's tenant says who it is by a secret, or by a token that it
//! signs with the key of a certificate (RFC 7523), and gets an access token of its own.
//!
//! Role: authenticate token
//!
//! The secret and the key come from the environment or from a file it names, are kept in memory, and no message,
//! log or `Debug` text shows them. There is no refresh token: the service signs in again.

use std::path::Path;
use std::sync::Arc;

use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::KeyPair;
use aws_lc_rs::signature::RSA_PSS_SHA256;
use serde_json::json;

use crate::b64;
use crate::oidc::now_secs;
use crate::signin::{Client, SignInError, Token, Tokens, grant};
use crate::tokens::random_hex;

/// The application's secret; else the file that holds it.
pub const SECRET_ENV: &str = "BICRAFT_SIGNIN_CLIENT_SECRET";
pub const SECRET_FILE_ENV: &str = "BICRAFT_SIGNIN_CLIENT_SECRET_FILE";
/// The PEM file of the application's certificate and its private key.
pub const CERTIFICATE_FILE_ENV: &str = "BICRAFT_SIGNIN_CLIENT_CERTIFICATE_FILE";
/// Largest file read, and longest secret.
const MAX_FILE: u64 = 256 * 1024;
const MAX_SECRET: usize = 4096;
/// How long a signed token says who the application is, in seconds.
const ASSERTED: i64 = 600;
const ASSERTION_TYPE: &str = "urn:ietf:params:oauth:client-assertion-type:jwt-bearer";

/// What an application says who it is by.
#[derive(Clone)]
pub struct Proof(Held);

#[derive(Clone)]
enum Held {
    Secret(Token),
    Certificate {
        key: Arc<KeyPair>,
        /// The SHA-256 digest of the certificate.
        thumbprint: String,
    },
}

impl std::fmt::Debug for Proof {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self.0 {
            Held::Secret(_) => "Proof(secret)",
            Held::Certificate { .. } => "Proof(certificate)",
        })
    }
}

fn read(path: &Path, what: &str) -> Result<String, String> {
    use std::io::Read as _;
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_FILE).read_to_string(&mut text))
        .map_err(|e| {
            format!(
                "the file of the application's {what} cannot be read ({})",
                e.kind()
            )
        })?;
    Ok(text)
}

impl Proof {
    pub fn secret(text: &str) -> Result<Self, String> {
        let t = text.trim();
        if t.is_empty() || t.len() > MAX_SECRET || t.chars().any(char::is_control) {
            return Err(format!(
                "the application's secret must be a text of 1 to {MAX_SECRET} bytes on one line"
            ));
        }
        Ok(Self(Held::Secret(Token::new(t))))
    }

    /// The certificate and the private key of a PEM text.
    pub fn certificate(pem: &str) -> Result<Self, String> {
        let part = |label: &str| {
            let (_, after) = pem.split_once(&format!("-----BEGIN {label}-----"))?;
            let (body, _) = after.split_once(&format!("-----END {label}-----"))?;
            let body: String = body.chars().filter(|c| !c.is_whitespace()).collect();
            bicraft_env::encode::unbase64(&body)
        };
        let certificate = part("CERTIFICATE").ok_or("the file holds no certificate (BEGIN CERTIFICATE)")?;
        let key = match (part("PRIVATE KEY"), part("RSA PRIVATE KEY")) {
            (Some(der), _) => KeyPair::from_pkcs8(&der),
            (None, Some(der)) => KeyPair::from_der(&der),
            (None, None) => {
                return Err(
                    "the file holds no private key without a passphrase (BEGIN PRIVATE KEY) beside the certificate"
                        .into(),
                );
            }
        };
        let key = key.map_err(|_| "the certificate's private key is no RSA key that BIcraft reads")?;
        Ok(Self(Held::Certificate {
            key: Arc::new(key),
            thumbprint: b64::encode(digest(&SHA256, &certificate).as_ref()),
        }))
    }

    /// The proof that the environment `var` gives: a secret, its file, or a certificate's file.
    pub fn from_env(var: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        let set = |name: &str| var(name).filter(|v| !v.trim().is_empty());
        let at = |name: &'static str| move |e: String| format!("{e} ({name})");
        if let Some(text) = set(SECRET_ENV) {
            return Self::secret(&text).map_err(at(SECRET_ENV));
        }
        if let Some(path) = set(SECRET_FILE_ENV) {
            let text = read(Path::new(&path), "secret").and_then(|t| Self::secret(&t));
            return text.map_err(at(SECRET_FILE_ENV));
        }
        if let Some(path) = set(CERTIFICATE_FILE_ENV) {
            let pem = read(Path::new(&path), "certificate").and_then(|t| Self::certificate(&t));
            return pem.map_err(at(CERTIFICATE_FILE_ENV));
        }
        Err(format!(
            "a service signs in with a secret or a certificate of its application: set {SECRET_ENV}, \
             {SECRET_FILE_ENV} or {CERTIFICATE_FILE_ENV} where bicraft runs (never in a command or a report)"
        ))
    }
}

/// The token that says, for some minutes, that `client` is the application of the certificate.
fn assertion(client: &Client, key: &KeyPair, thumbprint: &str) -> Result<String, SignInError> {
    let now = now_secs();
    let id = random_hex(16).map_err(SignInError::new)?;
    let head = json!({"alg": "PS256", "typ": "JWT", "x5t#S256": thumbprint});
    let claims = json!({
        "aud": client.endpoints.token,
        "iss": client.client_id,
        "sub": client.client_id,
        "jti": id,
        "nbf": now,
        "iat": now,
        "exp": now.saturating_add(ASSERTED),
    });
    let text = format!(
        "{}.{}",
        b64::encode(head.to_string().as_bytes()),
        b64::encode(claims.to_string().as_bytes())
    );
    let mut signature = vec![0u8; key.public_modulus_len()];
    key.sign(
        &RSA_PSS_SHA256,
        &SystemRandom::new(),
        text.as_bytes(),
        &mut signature,
    )
    .map_err(|_| SignInError::new("the certificate's private key cannot sign"))?;
    Ok(format!("{text}.{}", b64::encode(&signature)))
}

/// An access token of the application itself, for the scopes of `client` (each `<resource>/.default`).
pub fn sign_in(client: &Client, proof: &Proof) -> Result<Tokens, SignInError> {
    let scope = client.scopes.join(" ");
    let mut fields = vec![
        ("grant_type", "client_credentials"),
        ("client_id", client.client_id.as_str()),
        ("scope", scope.as_str()),
    ];
    let signed;
    match &proof.0 {
        Held::Secret(secret) => fields.push(("client_secret", secret.expose())),
        Held::Certificate { key, thumbprint } => {
            signed = assertion(client, key, thumbprint)?;
            fields.push(("client_assertion_type", ASSERTION_TYPE));
            fields.push(("client_assertion", &signed));
        }
    }
    grant(client, &fields)
}

#[cfg(all(test, feature = "fake-provider"))]
mod tests {
    use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der};
    use aws_lc_rs::rsa::KeySize;
    use aws_lc_rs::signature::KeyPair as _;

    use super::*;
    use crate::fake_provider::{self, CLIENT_ID, SECRET};
    use crate::signin::Endpoints;

    const SCOPE: &str = "https://database.windows.net/.default";

    fn pem(label: &str, der: &[u8]) -> String {
        let body = bicraft_env::encode::base64(der);
        format!("-----BEGIN {label}-----\n{body}\n-----END {label}-----\n")
    }

    /// The provider checks the secret, or the signature and the names of the token that stands for it.
    #[test]
    fn a_service_signs_in_by_its_secret_or_its_certificate() {
        let provider = fake_provider::start().unwrap();
        let endpoints = Endpoints::entra(&provider.authority(), "contoso.example").unwrap();
        let client = Client::new(endpoints, CLIENT_ID, vec![SCOPE.into()]).unwrap();
        let t = sign_in(&client, &Proof::secret(SECRET).unwrap()).unwrap();
        assert!(provider.valid(t.access.expose(), SCOPE) && t.refresh.is_none());
        let refused = sign_in(&client, &Proof::secret("another").unwrap()).unwrap_err();
        assert!(!refused.message.contains("another"), "{refused}");

        // (the provider knows a certificate by its digest: any bytes stand for one here)
        let key = KeyPair::generate(KeySize::Rsa2048).unwrap();
        let der: Pkcs8V1Der<'_> = key.as_der().unwrap();
        let files = |certificate: &[u8]| {
            Proof::certificate(&(pem("CERTIFICATE", certificate) + &pem("PRIVATE KEY", der.as_ref())))
                .unwrap()
        };
        provider.trust(b"the certificate", key.public_key().as_ref());
        let t = sign_in(&client, &files(b"the certificate")).unwrap();
        assert!(provider.valid(t.access.expose(), SCOPE));
        assert!(sign_in(&client, &files(b"another one")).is_err());
    }

    #[test]
    fn the_proof_comes_from_the_environment_and_is_never_shown() {
        let of = |name: &'static str, value: &'static str| {
            Proof::from_env(&move |k| (k == name).then(|| value.to_string()))
        };
        let p = of(SECRET_ENV, " hunter2 ").unwrap();
        assert_eq!(format!("{p:?}"), "Proof(secret)");
        let none = of("OTHER", "x").unwrap_err();
        assert!(none.contains(SECRET_ENV) && none.contains(CERTIFICATE_FILE_ENV));
        let gone = of(SECRET_FILE_ENV, "/no/such/file").unwrap_err();
        assert!(gone.contains(SECRET_FILE_ENV), "{gone}");
        assert!(of(SECRET_ENV, "two\nlines").is_err());
        assert!(Proof::certificate("-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----").is_err());
    }
}
