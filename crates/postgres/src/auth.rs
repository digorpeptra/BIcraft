//! Password authentication of PostgreSQL (PostgreSQL documentation, "Password Authentication"
//! and "SASL Authentication"): SCRAM-SHA-256 (RFC 5802 and RFC 7677, without channel binding),
//! the older md5 exchange, and the password in clear text (sent only inside TLS). Vertica's
//! servers also ask for a SHA-512 hash ([`sha512_password`]).
//!
//! The SCRAM client checks the server's signature, so a server that does not know the password's
//! verifier is refused. The password is used as its UTF-8 bytes, without SASLprep normalisation:
//! a password whose characters normalisation would change does not sign in (ASCII passwords are
//! unaffected).

use std::num::NonZeroU32;

use aws_lc_rs::{digest, hmac, pbkdf2, rand::SecureRandom};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use bicraft_data::connect::{ConnectError, ConnectErrorKind};

use crate::proto::protocol;

/// The mechanism BIcraft uses.
pub const SCRAM_SHA_256: &str = "SCRAM-SHA-256";
/// Most PBKDF2 iterations a server may ask for (PostgreSQL's default is 4096).
pub const MAX_ITERATIONS: u32 = 10_000_000;

/// The md5 answer: `md5` and the hex MD5 of (the hex MD5 of password and user) and the salt.
pub fn md5_password(user: &str, password: &str, salt: [u8; 4]) -> String {
    let inner = format!("{:x}", md5::compute(format!("{password}{user}")));
    let mut outer = inner.into_bytes();
    outer.extend_from_slice(&salt);
    format!("md5{:x}", md5::compute(outer))
}

fn sha512_hex(data: &[u8]) -> String {
    digest::digest(&digest::SHA512, data)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Vertica's SHA-512 answer (its authentication codes `65536` and `66048`; vertica-python,
/// `password.py`): `sha512` and the hex SHA-512 of (the hex SHA-512 of the password and the
/// user's 16-byte salt) and the 4-byte salt of the request.
pub fn sha512_password(password: &str, user_salt: &[u8], salt: [u8; 4]) -> String {
    let mut inner = password.as_bytes().to_vec();
    inner.extend_from_slice(user_salt);
    let mut outer = sha512_hex(&inner).into_bytes();
    outer.extend_from_slice(&salt);
    format!("sha512{}", sha512_hex(&outer))
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data)
        .as_ref()
        .to_vec()
}

fn sha256(data: &[u8]) -> Vec<u8> {
    digest::digest(&digest::SHA256, data).as_ref().to_vec()
}

fn salted(password: &str, salt: &[u8], iterations: NonZeroU32) -> [u8; 32] {
    let mut out = [0u8; 32];
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iterations,
        salt,
        password.as_bytes(),
        &mut out,
    );
    out
}

fn refused(message: &str) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Credentials,
        format!("PostgreSQL: SCRAM-SHA-256 authentication failed ({message})"),
    )
}

/// The attributes of a SCRAM message (`r=…,s=…,i=…`).
fn attribute(message: &str, name: char) -> Option<&str> {
    message.split(',').find_map(|part| {
        let mut chars = part.chars();
        (chars.next() == Some(name) && chars.next() == Some('=')).then(|| part.get(2..).unwrap_or(""))
    })
}

/// A SCRAM-SHA-256 exchange, client side.
pub struct Scram {
    nonce: String,
    client_first_bare: String,
    /// After the server's first message: the expected server signature.
    server_signature: Option<Vec<u8>>,
}

impl Scram {
    /// A fresh client nonce (18 random bytes, base64).
    pub fn new() -> Result<Self, ConnectError> {
        let mut raw = [0u8; 18];
        aws_lc_rs::rand::SystemRandom::new()
            .fill(&mut raw)
            .map_err(|_| protocol("no random numbers for the SCRAM nonce"))?;
        Ok(Self::with_nonce(&B64.encode(raw)))
    }

    /// An exchange with a given nonce (tests).
    pub fn with_nonce(nonce: &str) -> Self {
        // the user name travels in the startup message; PostgreSQL ignores the one here
        Self {
            nonce: nonce.to_string(),
            client_first_bare: format!("n=,r={nonce}"),
            server_signature: None,
        }
    }

    /// `client-first-message`: no channel binding (`n,,`).
    pub fn client_first(&self) -> Vec<u8> {
        format!("n,,{}", self.client_first_bare).into_bytes()
    }

    /// `client-final-message` answering `server-first-message`.
    pub fn client_final(&mut self, server_first: &[u8], password: &str) -> Result<Vec<u8>, ConnectError> {
        let server_first =
            std::str::from_utf8(server_first).map_err(|_| refused("the server's message is not text"))?;
        let nonce = attribute(server_first, 'r').ok_or_else(|| refused("no server nonce"))?;
        if !nonce.starts_with(&self.nonce) || nonce.len() <= self.nonce.len() {
            return Err(refused("the server's nonce does not extend the client's"));
        }
        let salt = attribute(server_first, 's')
            .and_then(|s| B64.decode(s).ok())
            .filter(|s| !s.is_empty() && s.len() <= 1024)
            .ok_or_else(|| refused("no salt"))?;
        let iterations = attribute(server_first, 'i')
            .and_then(|i| i.parse::<u32>().ok())
            .filter(|i| *i <= MAX_ITERATIONS)
            .and_then(NonZeroU32::new)
            .ok_or_else(|| refused("the iteration count is missing or out of range"))?;
        let salted = salted(password, &salt, iterations);
        let client_key = hmac(&salted, b"Client Key");
        let stored_key = sha256(&client_key);
        let without_proof = format!("c=biws,r={nonce}");
        let auth_message = format!("{},{server_first},{without_proof}", self.client_first_bare);
        let signature = hmac(&stored_key, auth_message.as_bytes());
        let proof: Vec<u8> = client_key.iter().zip(&signature).map(|(a, b)| a ^ b).collect();
        let server_key = hmac(&salted, b"Server Key");
        self.server_signature = Some(hmac(&server_key, auth_message.as_bytes()));
        Ok(format!("{without_proof},p={}", B64.encode(proof)).into_bytes())
    }

    /// Checks `server-final-message`.
    pub fn verify(&self, server_final: &[u8]) -> Result<(), ConnectError> {
        let text =
            std::str::from_utf8(server_final).map_err(|_| refused("the server's message is not text"))?;
        if let Some(e) = attribute(text, 'e') {
            return Err(refused(e));
        }
        let got = attribute(text, 'v')
            .and_then(|v| B64.decode(v).ok())
            .ok_or_else(|| refused("no server signature"))?;
        match &self.server_signature {
            // the signature proves the server, it is no secret of the client: plain equality
            Some(want) if *want == got => Ok(()),
            _ => Err(refused(
                "the server's signature is wrong: it does not know the password",
            )),
        }
    }
}

/// The server side of SCRAM-SHA-256, for the fake server: the stored and server keys of
/// `password` with `salt` and `iterations`, then the check of a client's final message.
#[cfg(feature = "fake-server")]
pub mod server {
    use super::*;

    /// Checks `client_final` against the exchange; returns the server's final message.
    pub fn verify(
        password: &str,
        salt: &[u8],
        iterations: u32,
        client_first_bare: &str,
        server_first: &str,
        client_final: &str,
    ) -> Option<String> {
        let salted = salted(password, salt, NonZeroU32::new(iterations)?);
        let stored_key = sha256(&hmac(&salted, b"Client Key"));
        let (without_proof, proof) = client_final.rsplit_once(",p=")?;
        let proof = B64.decode(proof).ok()?;
        let auth_message = format!("{client_first_bare},{server_first},{without_proof}");
        let signature = hmac(&stored_key, auth_message.as_bytes());
        let client_key: Vec<u8> = proof.iter().zip(&signature).map(|(a, b)| a ^ b).collect();
        if sha256(&client_key) != stored_key {
            return None;
        }
        let server_key = hmac(&salted, b"Server Key");
        Some(format!(
            "v={}",
            B64.encode(hmac(&server_key, auth_message.as_bytes()))
        ))
    }

    pub fn encode(bytes: &[u8]) -> String {
        B64.encode(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 7677, section 3: the SCRAM-SHA-256 example exchange (user "user", password
    /// "pencil").
    #[test]
    fn rfc_7677_example() {
        let mut s = Scram::with_nonce("rOprNGfwEbeRWgbNEkqO");
        s.client_first_bare = "n=user,r=rOprNGfwEbeRWgbNEkqO".into();
        let server_first =
            b"r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096";
        let fin = s.client_final(server_first, "pencil").unwrap();
        assert_eq!(
            String::from_utf8(fin).unwrap(),
            "c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,p=dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ="
        );
        assert!(
            s.verify(b"v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=")
                .is_ok()
        );
        assert!(
            s.verify(b"v=AAAATRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=")
                .is_err()
        );
        assert!(s.verify(b"e=invalid-proof").is_err());
    }

    #[test]
    fn hostile_server_first_messages_are_refused() {
        let mut s = Scram::with_nonce("abc");
        for bad in [
            &b"r=xyzdef,s=QUJD,i=4096"[..],
            b"r=abc,s=QUJD,i=4096",
            b"r=abcd,s=,i=4096",
            b"r=abcd,s=QUJD,i=0",
            b"r=abcd,s=QUJD,i=4000000000",
            b"\xFF",
        ] {
            assert_eq!(
                s.client_final(bad, "pw").unwrap_err().kind,
                ConnectErrorKind::Credentials
            );
        }
        // no signature computed yet
        assert!(s.verify(b"v=AAAA").is_err());
    }

    #[test]
    fn md5_answer() {
        // "md5" + md5(hex md5("secretu") + salt), computed with md5sum
        assert_eq!(
            md5_password("u", "secret", [1, 2, 3, 4]),
            "md5dffd2564502f75393b3854e1532b9fa6"
        );
    }

    #[test]
    fn sha512_answer() {
        // "sha512" + sha512(hex sha512("secret" + user salt) + salt), computed with sha512sum
        let a = sha512_password("secret", b"0123456789abcdef", [1, 2, 3, 4]);
        assert_eq!(
            a,
            "sha5127cbcbab05357262560bce9b2634bf6a666abc2c534bc89a6acdc871eed1573920ab906fbe2361794bf18d8c176d9c4ee97c327072d29866003bd6c9f841f224c"
        );
    }
}
