//! Certificate-bound access tokens (RFC 8705 §3): a token whose `cnf` claim carries an
//! `x5t#S256` thumbprint is accepted only from the client certificate with that thumbprint.
//! Role: validate token (server)
//!
//! The thumbprint is the SHA-256 of the leaf certificate's DER bytes, base64url without padding
//! (RFC 8705 §3.1). The server learns the client's certificate from the TLS-terminating proxy, in
//! a header it accepts only from trusted proxy addresses, or from its own TLS when it verifies
//! client certificates itself ([`ClientCert`]; docs/server/auth.md, "Certificate-bound tokens").

use serde_json::{Map, Value};

use crate::b64;
use crate::jwt::JwtError;

/// A SHA-256 certificate thumbprint.
pub type Thumbprint = [u8; 32];

/// Where a request's client certificate comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClientCert {
    /// Plain HTTP behind a TLS-terminating proxy: its certificate header names the certificate.
    #[default]
    Proxy,
    /// The server's own TLS verified this certificate (`None`: the client presented none); a
    /// certificate header is ignored.
    Tls(Option<Thumbprint>),
}

/// The thumbprint of a certificate (its DER bytes).
pub fn thumbprint(der: &[u8]) -> Thumbprint {
    let mut out = [0u8; 32];
    out.copy_from_slice(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, der).as_ref());
    out
}

/// What a request offers to the binding check: the presented certificate's thumbprint, and
/// whether tokens without `cnf` are refused (`--require-bound-tokens`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Binding {
    pub presented: Option<Thumbprint>,
    pub required: bool,
}

impl Binding {
    /// Checks validated claims: a `cnf` with `x5t#S256` must name the presented certificate; a
    /// `cnf` with only other confirmation methods (DPoP's `jkt`, a `jwk`) cannot be honoured here
    /// and is refused; no `cnf` passes unless binding is required.
    pub fn check(&self, claims: &Map<String, Value>) -> Result<(), JwtError> {
        let Some(cnf) = claims.get("cnf") else {
            return if self.required {
                Err(JwtError::NotBound)
            } else {
                Ok(())
            };
        };
        let bound = cnf
            .as_object()
            .and_then(|o| o.get("x5t#S256"))
            .and_then(Value::as_str)
            .and_then(decode_b64url)
            .ok_or(JwtError::UnsupportedConfirmation)?;
        match self.presented {
            None => Err(JwtError::NoCertificate),
            Some(p) if p == bound => Ok(()),
            Some(_) => Err(JwtError::WrongCertificate),
        }
    }
}

/// The thumbprint a trusted proxy's header carries: base64url (43 characters, RFC 8705's own
/// form) or hex (64 digits, case-insensitive, `:` separators allowed: the fingerprint form proxies
/// commonly give).
/// `Ok(None)` for an empty value (no certificate); `Err` for anything else.
pub fn header_thumbprint(value: &str) -> Result<Option<Thumbprint>, &'static str> {
    const MALFORMED: &str = "malformed client certificate header";
    let v = value.trim();
    if v.is_empty() {
        return Ok(None);
    }
    if v.len() == 43 {
        return decode_b64url(v).map(Some).ok_or(MALFORMED);
    }
    let digits: String = v.chars().filter(|&c| c != ':').collect();
    if digits.len() != 64 {
        return Err(MALFORMED);
    }
    let bytes = b64::unhex(&digits).ok_or(MALFORMED)?;
    Thumbprint::try_from(bytes.as_slice())
        .map(Some)
        .map_err(|_| MALFORMED)
}

fn decode_b64url(s: &str) -> Option<Thumbprint> {
    if s.len() != 43 {
        return None;
    }
    Thumbprint::try_from(b64::decode(s)?.as_slice()).ok()
}
