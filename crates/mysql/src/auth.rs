//! The sign-in answers (MySQL Source Code Documentation, *Connection Phase*, *Authentication
//! Methods*):
//!
//! - `mysql_native_password`: `SHA1(password) XOR SHA1(nonce + SHA1(SHA1(password)))`;
//! - `caching_sha2_password`, fast path:
//!   `SHA256(password) XOR SHA256(SHA256(SHA256(password)) + nonce)`; the full path sends the
//!   password itself, which BIcraft does only inside TLS (the RSA exchange that would protect it
//!   on an unencrypted connection is not implemented);
//! - `sha256_password` and `mysql_clear_password`: the password, inside TLS only.
//!
//! An empty password answers with no bytes. The nonce is the 20-byte scramble of the handshake
//! or of an authentication switch.

use aws_lc_rs::digest::{Context, SHA1_FOR_LEGACY_USE_ONLY, SHA256, digest};

pub const NATIVE: &str = "mysql_native_password";
pub const CACHING_SHA2: &str = "caching_sha2_password";
pub const SHA256_PASSWORD: &str = "sha256_password";
pub const CLEAR: &str = "mysql_clear_password";

fn xor(a: &[u8], b: &[u8]) -> Vec<u8> {
    a.iter().zip(b).map(|(x, y)| x ^ y).collect()
}

/// The first 20 bytes of the nonce (servers may send a trailing NUL).
fn seed(nonce: &[u8]) -> &[u8] {
    nonce.get(..20).unwrap_or(nonce)
}

/// The `mysql_native_password` answer.
pub fn native(password: &str, nonce: &[u8]) -> Vec<u8> {
    if password.is_empty() {
        return Vec::new();
    }
    let h1 = digest(&SHA1_FOR_LEGACY_USE_ONLY, password.as_bytes());
    let h2 = digest(&SHA1_FOR_LEGACY_USE_ONLY, h1.as_ref());
    let mut c = Context::new(&SHA1_FOR_LEGACY_USE_ONLY);
    c.update(seed(nonce));
    c.update(h2.as_ref());
    xor(h1.as_ref(), c.finish().as_ref())
}

/// The `caching_sha2_password` fast-path answer.
pub fn caching_sha2(password: &str, nonce: &[u8]) -> Vec<u8> {
    if password.is_empty() {
        return Vec::new();
    }
    let h1 = digest(&SHA256, password.as_bytes());
    let h2 = digest(&SHA256, h1.as_ref());
    let mut c = Context::new(&SHA256);
    c.update(h2.as_ref());
    c.update(seed(nonce));
    xor(h1.as_ref(), c.finish().as_ref())
}

/// The password as the full paths send it: its bytes and a NUL.
pub fn clear(password: &str) -> Vec<u8> {
    let mut v = password.as_bytes().to_vec();
    v.push(0);
    v
}

/// The first answer for `plugin`, or `None` for a method BIcraft does not use. `encrypted`: the
/// connection runs inside TLS (the clear-text methods answer only then).
pub fn answer(plugin: &str, password: &str, nonce: &[u8], encrypted: bool) -> Option<Vec<u8>> {
    match plugin {
        NATIVE => Some(native(password, nonce)),
        CACHING_SHA2 => Some(caching_sha2(password, nonce)),
        SHA256_PASSWORD | CLEAR if encrypted => Some(clear(password)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn scrambles() {
        let nonce: Vec<u8> = (1..=20).collect();
        // computed by hand from the formulas above with SHA-1 / SHA-256 of the inputs
        let n = native("secret", &nonce);
        assert_eq!(n.len(), 20);
        let h1 = digest(&SHA1_FOR_LEGACY_USE_ONLY, b"secret");
        let h2 = digest(&SHA1_FOR_LEGACY_USE_ONLY, h1.as_ref());
        let mut both = nonce.clone();
        both.extend_from_slice(h2.as_ref());
        let h3 = digest(&SHA1_FOR_LEGACY_USE_ONLY, &both);
        // the server's check: SHA1(answer XOR SHA1(nonce + stored)) == stored
        let back = xor(&n, h3.as_ref());
        assert_eq!(
            hex(digest(&SHA1_FOR_LEGACY_USE_ONLY, &back).as_ref()),
            hex(h2.as_ref())
        );
        let c = caching_sha2("secret", &nonce);
        assert_eq!(c.len(), 32);
        let s1 = digest(&SHA256, b"secret");
        let s2 = digest(&SHA256, s1.as_ref());
        let mut both = s2.as_ref().to_vec();
        both.extend_from_slice(&nonce);
        let s3 = digest(&SHA256, &both);
        assert_eq!(xor(&c, s3.as_ref()), s1.as_ref());
        // a trailing NUL after the 20 bytes changes nothing
        let mut n21 = nonce.clone();
        n21.push(0);
        assert_eq!(native("secret", &n21), n);
        assert!(native("", &nonce).is_empty() && caching_sha2("", &nonce).is_empty());
        assert_eq!(answer(CLEAR, "pw", &nonce, true), Some(b"pw\0".to_vec()));
        assert_eq!(answer(CLEAR, "pw", &nonce, false), None);
        assert_eq!(answer("auth_gssapi_client", "pw", &nonce, true), None);
    }
}
