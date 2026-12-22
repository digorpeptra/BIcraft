//! The O5LOGON password sign-in (docs/formats/oracle.md, *Sign-in*): the server sends a
//! verifier type, its salt (`AUTH_VFR_DATA`) and its half of a session key encrypted with a hash
//! of the password (`AUTH_SESSKEY`); the client decrypts it, sends its own half encrypted the
//! same way, derives the session key from both halves and sends the password encrypted with it.
//! The server proves it knew the password by sending `SERVER_TO_CLIENT` encrypted with the same
//! key (`AUTH_SVR_RESPONSE`).
//!
//! The 12c verifier hashes the password with PBKDF2-HMAC-SHA512 then SHA-512 (AES-256 keys); the
//! 11g verifier with SHA-1 (AES-192 keys, an MD5-based session key). Other verifiers (10g's DES)
//! are refused. AES runs in CBC mode with a zero IV. Nothing here is logged; the password and keys
//! never appear in errors.
//!
//! Role: authenticate connector

use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};

/// Verifier types.
pub const VERIFIER_11G_1: u32 = 0xb152;
pub const VERIFIER_11G_2: u32 = 0x1b25;
pub const VERIFIER_12C: u32 = 0x4815;

/// The salt suffix of the 12c password key.
const SPEEDY_SALT: &[u8] = b"AUTH_PBKDF2_SPEEDY_KEY";
/// What the server's proof decrypts to (after 16 random bytes).
pub const SERVER_TO_CLIENT: &[u8] = b"SERVER_TO_CLIENT";
/// Bounds of the iteration counts a server may ask for (its defaults are 4096 and 3).
pub const MAX_ITERATIONS: u32 = 1_000_000;

/// The kind of verifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verifier {
    V11g,
    V12c,
}

impl Verifier {
    /// The verifier of a type number, or why BIcraft refuses it.
    pub fn of(code: u32) -> Result<Self, String> {
        match code {
            VERIFIER_12C => Ok(Verifier::V12c),
            VERIFIER_11G_1 | VERIFIER_11G_2 => Ok(Verifier::V11g),
            c => Err(format!(
                "the server asks for password verifier type {c:#x}; BIcraft signs in with the 12c and 11g \
                 verifiers only (10g's is not supported)"
            )),
        }
    }

    /// The AES key length.
    pub fn key_len(self) -> usize {
        match self {
            Verifier::V12c => 32,
            Verifier::V11g => 24,
        }
    }
}

/// AES in CBC mode with a zero IV over whole blocks; `pad`: add 1 to 16 bytes of the pad length
/// first (always at least one).
fn cbc(key: &[u8], data: &[u8], encrypt: bool, pad: bool) -> Result<Vec<u8>, String> {
    let mut buf = data.to_vec();
    if pad {
        let n = 16 - buf.len() % 16;
        buf.extend(std::iter::repeat_n(n as u8, n));
    }
    if !buf.len().is_multiple_of(16) {
        return Err("encrypted data that is not whole AES blocks".into());
    }
    enum Cipher {
        K192(Box<aes::Aes192>),
        K256(Box<aes::Aes256>),
    }
    let c = match key.len() {
        24 => Cipher::K192(Box::new(aes::Aes192::new_from_slice(key).map_err(|_| "bad key")?)),
        32 => Cipher::K256(Box::new(aes::Aes256::new_from_slice(key).map_err(|_| "bad key")?)),
        n => return Err(format!("an AES key of {n} bytes")),
    };
    let mut prev = [0u8; 16];
    for chunk in buf.as_chunks_mut::<16>().0 {
        let mut block = aes::Block::default();
        if encrypt {
            for (b, (x, p)) in block.iter_mut().zip(chunk.iter().zip(prev.iter())) {
                *b = x ^ p;
            }
            match &c {
                Cipher::K192(k) => k.encrypt_block(&mut block),
                Cipher::K256(k) => k.encrypt_block(&mut block),
            }
            chunk.copy_from_slice(&block);
            prev.copy_from_slice(&block);
        } else {
            block.copy_from_slice(chunk);
            let cipher_block: [u8; 16] = block.into();
            match &c {
                Cipher::K192(k) => k.decrypt_block(&mut block),
                Cipher::K256(k) => k.decrypt_block(&mut block),
            }
            for (out, (x, p)) in chunk.iter_mut().zip(block.iter().zip(prev.iter())) {
                *out = x ^ p;
            }
            prev = cipher_block;
        }
    }
    Ok(buf)
}

/// AES-CBC encryption with padding.
pub fn encrypt(key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    cbc(key, data, true, true)
}

/// AES-CBC encryption of whole blocks, without padding.
pub fn encrypt_blocks(key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    cbc(key, data, true, false)
}

/// AES-CBC decryption (no padding removed).
pub fn decrypt(key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    cbc(key, data, false, false)
}

/// PBKDF2-HMAC-SHA512.
pub fn pbkdf2(secret: &[u8], salt: &[u8], len: usize, iterations: u32) -> Result<Vec<u8>, String> {
    let n = std::num::NonZeroU32::new(iterations).ok_or("an iteration count of 0")?;
    let mut out = vec![0u8; len];
    aws_lc_rs::pbkdf2::derive(aws_lc_rs::pbkdf2::PBKDF2_HMAC_SHA512, n, salt, secret, &mut out);
    Ok(out)
}

/// The password key of the 12c verifier, sent back encrypted as the "speedy key".
pub fn password_key_12c(password: &[u8], salt: &[u8], iterations: u32) -> Result<Vec<u8>, String> {
    let mut s = salt.to_vec();
    s.extend_from_slice(SPEEDY_SALT);
    pbkdf2(password, &s, 64, iterations)
}

/// The hash of the password that encrypts the session key halves, and the 12c password key.
pub fn password_hash(
    v: Verifier,
    password: &[u8],
    salt: &[u8],
    iterations: u32,
) -> Result<(Vec<u8>, Option<Vec<u8>>), String> {
    match v {
        Verifier::V12c => {
            let key = password_key_12c(password, salt, iterations)?;
            let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA512);
            ctx.update(&key);
            ctx.update(salt);
            let hash = ctx.finish().as_ref().get(..32).unwrap_or_default().to_vec();
            Ok((hash, Some(key)))
        }
        Verifier::V11g => {
            let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY);
            ctx.update(password);
            ctx.update(salt);
            let mut hash = ctx.finish().as_ref().to_vec();
            hash.extend_from_slice(&[0u8; 4]);
            Ok((hash, None))
        }
    }
}

/// The session key both sides derive from the server's half `a` and the client's half `b`.
pub fn session_key(
    v: Verifier,
    a: &[u8],
    b: &[u8],
    csk_salt: Option<&[u8]>,
    iterations: u32,
) -> Result<Vec<u8>, String> {
    let keylen = v.key_len();
    if a.len() == 48 {
        // the 11g form: MD5 of the halves' bytes 16..40 exclusive-or'd
        let (Some(a), Some(b)) = (a.get(16..40), b.get(16..40)) else {
            return Err("a session key half too short".into());
        };
        let x: Vec<u8> = a.iter().zip(b).map(|(p, q)| p ^ q).collect();
        let mut key = md5::compute(x.get(..16).unwrap_or_default()).0.to_vec();
        key.extend_from_slice(&md5::compute(x.get(16..).unwrap_or_default()).0);
        key.truncate(keylen);
        return Ok(key);
    }
    let (Some(ak), Some(bk)) = (a.get(..keylen), b.get(..keylen)) else {
        return Err("a session key half too short".into());
    };
    let salt = csk_salt.ok_or("no AUTH_PBKDF2_CSK_SALT for the session key")?;
    let mut both = bk.to_vec();
    both.extend_from_slice(ak);
    pbkdf2(hex(&both).as_bytes(), salt, keylen, iterations)
}

/// Upper-case hexadecimal.
pub fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push_str(&format!("{x:02X}"));
    }
    s
}

/// The bytes of hexadecimal text.
pub fn unhex(t: &str) -> Result<Vec<u8>, String> {
    let t = t.trim();
    if !t.len().is_multiple_of(2) || t.len() > 4096 {
        return Err("hexadecimal text of an odd or too large length".into());
    }
    let digit = |c: u8| -> Result<u8, String> {
        match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            b'A'..=b'F' => Ok(c - b'A' + 10),
            _ => Err("text that is not hexadecimal".into()),
        }
    };
    t.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[h, l]| Ok((digit(*h)? << 4) | digit(*l)?))
        .collect()
}

/// `n` random bytes.
pub fn random(n: usize) -> Result<Vec<u8>, String> {
    let mut b = vec![0u8; n];
    SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| "no random numbers".to_string())?;
    Ok(b)
}

/// What the server sent in the first phase.
#[derive(Debug, Clone)]
pub struct Challenge {
    pub verifier: Verifier,
    /// `AUTH_VFR_DATA`, the verifier's salt.
    pub salt: Vec<u8>,
    /// `AUTH_SESSKEY`: the server's half, encrypted.
    pub server_key: Vec<u8>,
    /// `AUTH_PBKDF2_VGEN_COUNT` (12c).
    pub vgen_count: u32,
    /// `AUTH_PBKDF2_CSK_SALT` (12c).
    pub csk_salt: Option<Vec<u8>>,
    /// `AUTH_PBKDF2_SDER_COUNT` (12c).
    pub sder_count: u32,
}

/// A count of the server's, bounded.
fn count(v: Option<&String>, name: &str) -> Result<u32, String> {
    let n: u32 = v
        .ok_or_else(|| format!("the server sent no {name}"))?
        .trim()
        .parse()
        .map_err(|_| format!("the server's {name} is not a number"))?;
    if n == 0 || n > MAX_ITERATIONS {
        return Err(format!("the server's {name} {n} is out of range"));
    }
    Ok(n)
}

impl Challenge {
    /// The challenge of the first phase's session data.
    pub fn of(verifier_type: u32, data: &std::collections::HashMap<String, String>) -> Result<Self, String> {
        let verifier = Verifier::of(verifier_type)?;
        let get = |k: &str| data.get(k).ok_or_else(|| format!("the server sent no {k}"));
        let salt = unhex(get("AUTH_VFR_DATA")?)?;
        let server_key = unhex(get("AUTH_SESSKEY")?)?;
        if !matches!(server_key.len(), 32 | 48) {
            return Err("the server's session key half is neither 32 nor 48 bytes".into());
        }
        let (vgen_count, csk_salt, sder_count) = match verifier {
            Verifier::V12c => (
                count(data.get("AUTH_PBKDF2_VGEN_COUNT"), "AUTH_PBKDF2_VGEN_COUNT")?,
                data.get("AUTH_PBKDF2_CSK_SALT").map(|s| unhex(s)).transpose()?,
                if server_key.len() == 48 {
                    0
                } else {
                    count(data.get("AUTH_PBKDF2_SDER_COUNT"), "AUTH_PBKDF2_SDER_COUNT")?
                },
            ),
            Verifier::V11g => (0, None, 0),
        };
        Ok(Self {
            verifier,
            salt,
            server_key,
            vgen_count,
            csk_salt,
            sder_count,
        })
    }
}

/// What the client sends in the second phase, and the session key that checks the server.
pub struct Answer {
    /// `AUTH_SESSKEY`: the client's half, encrypted, in hexadecimal.
    pub client_key: String,
    /// `AUTH_PBKDF2_SPEEDY_KEY` (12c).
    pub speedy_key: Option<String>,
    /// `AUTH_PASSWORD`: the password after 16 random bytes, encrypted with the session key.
    pub password: String,
    pub session_key: Vec<u8>,
}

impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Answer(***)")
    }
}

/// The client's answer to `c` for `password`.
pub fn answer(c: &Challenge, password: &[u8]) -> Result<Answer, String> {
    let (hash, password_key) = password_hash(c.verifier, password, &c.salt, c.vgen_count)?;
    let a = decrypt(&hash, &c.server_key)?;
    let b = random(a.len())?;
    let encrypted_b = encrypt(&hash, &b)?;
    let client_key = hex(encrypted_b.get(..a.len()).unwrap_or_default());
    let session_key = session_key(c.verifier, &a, &b, c.csk_salt.as_deref(), c.sder_count)?;
    let speedy_key = match &password_key {
        Some(k) => {
            let mut plain = random(16)?;
            plain.extend_from_slice(k);
            let e = encrypt(&session_key, &plain)?;
            Some(hex(e.get(..80).unwrap_or_default()))
        }
        None => None,
    };
    let mut plain = random(16)?;
    plain.extend_from_slice(password);
    let encrypted_password = encrypt(&session_key, &plain)?;
    Ok(Answer {
        client_key,
        speedy_key,
        password: hex(&encrypted_password),
        session_key,
    })
}

/// Whether the server's `AUTH_SVR_RESPONSE` proves it knew the password.
pub fn server_proves(session_key: &[u8], response: Option<&str>) -> bool {
    let Some(r) = response else {
        return false;
    };
    let Ok(b) = unhex(r) else {
        return false;
    };
    decrypt(session_key, &b).is_ok_and(|p| p.get(16..32) == Some(SERVER_TO_CLIENT))
}

/// The password of an encrypted `AUTH_PASSWORD` (the server's side, for the fake server): after
/// the 16 random bytes, without the padding.
pub fn decrypt_password(session_key: &[u8], hex_text: &str) -> Result<Vec<u8>, String> {
    let p = decrypt(session_key, &unhex(hex_text)?)?;
    let pad = usize::from(*p.last().ok_or("an empty password block")?);
    if !(1..=16).contains(&pad) || p.len() < 16 + pad {
        return Err("a password block with bad padding".into());
    }
    Ok(p.get(16..p.len() - pad).unwrap_or_default().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aes_matches_the_fips_197_vectors() {
        // FIPS-197, appendix C.2 and C.3
        let plain = unhex("00112233445566778899aabbccddeeff").unwrap();
        let k192 = unhex("000102030405060708090a0b0c0d0e0f1011121314151617").unwrap();
        let k256 = unhex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f").unwrap();
        assert_eq!(
            hex(&encrypt_blocks(&k192, &plain).unwrap()),
            "DDA97CA4864CDFE06EAF70A0EC0D7191"
        );
        assert_eq!(
            hex(&encrypt_blocks(&k256, &plain).unwrap()),
            "8EA2B7CA516745BFEAFC49904B496089"
        );
        let two = [plain.clone(), plain.clone()].concat();
        let e = encrypt(&k256, &two).unwrap();
        assert_eq!(e.len(), 48, "a whole block of padding after whole blocks");
        assert_eq!(decrypt(&k256, &e).unwrap().get(..32), Some(&two[..]));
        assert!(decrypt(&k256, &[1, 2, 3]).is_err());
    }

    #[test]
    fn both_sides_derive_the_same_session_key() {
        for v in [Verifier::V12c, Verifier::V11g] {
            let salt = random(16).unwrap();
            let (hash, _) = password_hash(v, b"tiger", &salt, 4096).unwrap();
            let half = random(if v == Verifier::V12c { 32 } else { 48 }).unwrap();
            let mut data = std::collections::HashMap::new();
            data.insert("AUTH_VFR_DATA".to_string(), hex(&salt));
            data.insert(
                "AUTH_SESSKEY".to_string(),
                hex(&encrypt_blocks(&hash, &half).unwrap()),
            );
            data.insert("AUTH_PBKDF2_VGEN_COUNT".to_string(), "4096".into());
            data.insert("AUTH_PBKDF2_SDER_COUNT".to_string(), "3".into());
            data.insert("AUTH_PBKDF2_CSK_SALT".to_string(), hex(&random(16).unwrap()));
            let code = if v == Verifier::V12c {
                VERIFIER_12C
            } else {
                VERIFIER_11G_1
            };
            let c = Challenge::of(code, &data).unwrap();
            let a = answer(&c, b"tiger").unwrap();
            // the server's side: the client's half, then the key, then the password
            let b = decrypt(&hash, &unhex(&a.client_key).unwrap()).unwrap();
            let salt2 = c.csk_salt.clone();
            let key = session_key(v, &half, &b, salt2.as_deref(), 3).unwrap();
            assert_eq!(key, a.session_key);
            assert_eq!(decrypt_password(&key, &a.password).unwrap(), b"tiger");
            let mut proof = random(16).unwrap();
            proof.extend_from_slice(SERVER_TO_CLIENT);
            assert!(server_proves(&key, Some(&hex(&encrypt(&key, &proof).unwrap()))));
            assert!(!server_proves(&key, Some("00")));
            assert!(!format!("{a:?}").contains(&a.password));
        }
        assert!(Verifier::of(0x939).is_err());
    }
}
