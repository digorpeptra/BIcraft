//! The password of Exasol's sign-in, encrypted with the server's RSA public key (Exasol's
//! WebSocket API, `login`: PKCS #1 v1.5 padding, then Base64): RSAES-PKCS1-v1_5 encryption as
//! RFC 8017 §7.2.1 defines it, `EM = 0x00 ‖ 0x02 ‖ PS ‖ 0x00 ‖ M` with `PS` random non-zero
//! bytes, raised to the public exponent modulo the modulus (`num-bigint`). The key comes as the
//! hexadecimal modulus and exponent of the server's answer. Only encryption with a public key
//! is done here; the fake server's decryption ([`decrypt`]) serves the tests.
//!
//! Role: authenticate connector

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use num_bigint::BigUint;

/// Smallest and largest moduli accepted (bits).
pub const MIN_BITS: u64 = 1024;
pub const MAX_BITS: u64 = 8192;

/// An RSA public key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey {
    n: BigUint,
    e: BigUint,
}

fn hex(what: &str, t: &str) -> Result<BigUint, String> {
    let t = t.trim();
    if t.is_empty() || t.len() > (MAX_BITS / 4) as usize + 2 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("the server's public key {what} is not hexadecimal"));
    }
    BigUint::parse_bytes(t.as_bytes(), 16)
        .ok_or_else(|| format!("the server's public key {what} is not hexadecimal"))
}

impl PublicKey {
    /// The key of the hexadecimal `modulus` and `exponent` (`publicKeyModulus`,
    /// `publicKeyExponent`): a modulus of [`MIN_BITS`] to [`MAX_BITS`] bits, an odd exponent
    /// above 1 and below it.
    pub fn from_hex(modulus: &str, exponent: &str) -> Result<Self, String> {
        let n = hex("modulus", modulus)?;
        let e = hex("exponent", exponent)?;
        if !(MIN_BITS..=MAX_BITS).contains(&n.bits()) || !n.bit(0) {
            return Err(format!(
                "the server's public key has a modulus of {} bits (expected an odd one of {MIN_BITS} to {MAX_BITS})",
                n.bits()
            ));
        }
        if e <= BigUint::from(1u8) || e >= n || !e.bit(0) {
            return Err("the server's public key has an invalid exponent".into());
        }
        Ok(Self { n, e })
    }

    /// The modulus length in bytes.
    fn k(&self) -> usize {
        usize::try_from(self.n.bits().div_ceil(8)).unwrap_or(usize::MAX)
    }

    /// `message` encrypted (RSAES-PKCS1-v1_5), `k` bytes.
    pub fn encrypt(&self, message: &[u8]) -> Result<Vec<u8>, String> {
        let k = self.k();
        if message.len().saturating_add(11) > k {
            return Err(format!(
                "the password is too long for the server's {}-bit key",
                self.n.bits()
            ));
        }
        let rng = SystemRandom::new();
        let mut ps = vec![0u8; k - message.len() - 3];
        let mut fill = [0u8; 64];
        let mut at = 0usize;
        let mut rounds = 0usize;
        while at < ps.len() {
            rounds += 1;
            if rounds > 10_000 {
                return Err("no random bytes from the system".into());
            }
            rng.fill(&mut fill)
                .map_err(|_| "no random bytes from the system".to_string())?;
            for b in fill.iter().copied().filter(|b| *b != 0) {
                if let Some(slot) = ps.get_mut(at) {
                    *slot = b;
                    at += 1;
                }
            }
        }
        let mut em = Vec::with_capacity(k);
        em.extend_from_slice(&[0x00, 0x02]);
        em.extend_from_slice(&ps);
        em.push(0x00);
        em.extend_from_slice(message);
        let c = BigUint::from_bytes_be(&em).modpow(&self.e, &self.n);
        Ok(left_pad(&c.to_bytes_be(), k))
    }

    /// `password` encrypted and in Base64, as the sign-in sends it.
    pub fn encrypt_password(&self, password: &str) -> Result<String, String> {
        self.encrypt(password.as_bytes()).map(|c| B64.encode(c))
    }
}

fn left_pad(b: &[u8], k: usize) -> Vec<u8> {
    let mut out = vec![0u8; k.saturating_sub(b.len())];
    out.extend_from_slice(b);
    out
}

/// Decrypts `cipher` (Base64) with the private exponent `d` of the modulus `n` and strips the
/// PKCS #1 v1.5 padding: the message, or `None` when the padding is wrong (the fake server's
/// check of a password).
pub fn decrypt(n_hex: &str, d_hex: &str, cipher: &str) -> Option<Vec<u8>> {
    let n = BigUint::parse_bytes(n_hex.trim().as_bytes(), 16)?;
    let d = BigUint::parse_bytes(d_hex.trim().as_bytes(), 16)?;
    let c = B64.decode(cipher.trim()).ok()?;
    let k = usize::try_from(n.bits().div_ceil(8)).ok()?;
    if c.len() != k {
        return None;
    }
    let m = BigUint::from_bytes_be(&c);
    if m >= n {
        return None;
    }
    let em = left_pad(&m.modpow(&d, &n).to_bytes_be(), k);
    let rest = em.strip_prefix(&[0x00, 0x02][..])?;
    let zero = rest.iter().position(|b| *b == 0)?;
    if zero < 8 {
        return None;
    }
    rest.get(zero + 1..).map(<[u8]>::to_vec)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = include_str!("../testdata/login-key.txt");

    fn part(name: &str) -> &'static str {
        KEY.lines()
            .find_map(|l| l.strip_prefix(&format!("{name}=")))
            .unwrap()
    }

    #[test]
    fn passwords_decrypt_with_the_private_key_and_padding_is_random() {
        let key = PublicKey::from_hex(part("n"), part("e")).unwrap();
        let a = key.encrypt_password("pässword").unwrap();
        let b = key.encrypt_password("pässword").unwrap();
        assert_ne!(a, b);
        for c in [a, b] {
            assert_eq!(
                decrypt(part("n"), part("d"), &c).as_deref(),
                Some("pässword".as_bytes())
            );
        }
        assert_eq!(decrypt(part("n"), part("d"), "AAAA"), None);
        // a 1024-bit key holds at most 117 bytes
        assert!(key.encrypt(&[b'p'; 117]).is_ok());
        assert!(key.encrypt(&[b'p'; 118]).is_err());
    }

    #[test]
    fn bad_keys_are_refused() {
        for (n, e) in [
            ("", "10001"),
            ("zz", "10001"),
            ("ff", "10001"),
            (part("n"), "1"),
            (part("n"), "10000"),
            (part("n"), part("n")),
        ] {
            assert!(PublicKey::from_hex(n, e).is_err(), "{n} {e}");
        }
        let long = "f".repeat(5000);
        assert!(PublicKey::from_hex(&long, "3").is_err());
    }
}
