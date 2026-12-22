//! The sign-in of SAP HANA's protocol (SAP HANA SQL Command Network Protocol Reference,
//! "Authentication"): the client challenge, the server's data (salt, server challenge and, for
//! `SCRAMPBKDF2SHA256`, an iteration count), the client proof, and the check of the server's
//! proof in the connect reply (`SCRAMPBKDF2SHA256`), computed with `aws-lc-rs`'s SHA-256, HMAC and
//! PBKDF2. See docs/formats/hana.md, *Connection*.
//!
//! Role: authenticate connector

use std::num::NonZeroU32;

use aws_lc_rs::rand::SecureRandom;
use aws_lc_rs::{digest, hmac, pbkdf2};

use crate::cesu;
use crate::proto;

pub const SCRAMSHA256: &str = "SCRAMSHA256";
pub const SCRAMPBKDF2SHA256: &str = "SCRAMPBKDF2SHA256";

/// Bytes of the client challenge.
pub const CHALLENGE_LEN: usize = 64;
/// Most PBKDF2 iterations a server may ask for (SAP's default is 15 000).
pub const MAX_ITERATIONS: u32 = 10_000_000;

/// A random client challenge.
pub fn client_challenge() -> Result<[u8; CHALLENGE_LEN], String> {
    let mut c = [0u8; CHALLENGE_LEN];
    aws_lc_rs::rand::SystemRandom::new()
        .fill(&mut c)
        .map_err(|_| "no random numbers for the sign-in".to_string())?;
    Ok(c)
}

/// What the server sends for the method it picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerData {
    pub salt: Vec<u8>,
    pub challenge: Vec<u8>,
    /// `SCRAMPBKDF2SHA256` only.
    pub iterations: Option<u32>,
}

/// Reads the server's data (a field list) for `method`.
pub fn server_data(method: &str, b: &[u8]) -> Result<ServerData, String> {
    let f = proto::parse_fields(b)?;
    let (salt, challenge) = match (f.first(), f.get(1)) {
        (Some(s), Some(c)) if !s.is_empty() && !c.is_empty() => (s.to_vec(), c.to_vec()),
        _ => return Err("the server's sign-in data lacks its salt or challenge".into()),
    };
    let iterations = if method == SCRAMPBKDF2SHA256 {
        let r: [u8; 4] = f
            .get(2)
            .and_then(|r| <[u8; 4]>::try_from(*r).ok())
            .ok_or("the server's sign-in data lacks its iteration count")?;
        let n = u32::from_be_bytes(r);
        if n == 0 || n > MAX_ITERATIONS {
            return Err(format!("the server asks for {n} PBKDF2 iterations"));
        }
        Some(n)
    } else {
        None
    };
    Ok(ServerData {
        salt,
        challenge,
        iterations,
    })
}

/// The server's data as a field list (the fake server's side).
pub fn server_data_fields(d: &ServerData) -> Result<Vec<u8>, String> {
    let rounds = d.iterations.map(u32::to_be_bytes);
    let mut list: Vec<&[u8]> = vec![&d.salt, &d.challenge];
    if let Some(r) = &rounds {
        list.push(r);
    }
    proto::fields(&list)
}

fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key);
    let mut ctx = hmac::Context::with_key(&k);
    for p in parts {
        ctx.update(p);
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(ctx.sign().as_ref());
    out
}

fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(digest::digest(&digest::SHA256, data).as_ref());
    out
}

/// The salted password of `method`: `HMAC(password, salt)`, or `PBKDF2(password, salt,
/// iterations)`.
fn salted(method: &str, password: &str, d: &ServerData) -> Result<[u8; 32], String> {
    let password = cesu::encode(password);
    match (method, d.iterations) {
        (SCRAMSHA256, _) => Ok(hmac(&password, &[&d.salt])),
        (SCRAMPBKDF2SHA256, Some(n)) => {
            let n = NonZeroU32::new(n).ok_or("no PBKDF2 iterations")?;
            let mut salted = [0u8; 32];
            pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, n, &d.salt, &password, &mut salted);
            Ok(salted)
        }
        _ => Err(format!(
            "the sign-in method {method}, which BIcraft does not speak"
        )),
    }
}

/// The client proof of `method`, as the one-field list the connect request sends:
/// `HMAC(SHA256(key), salt ‖ server challenge ‖ client challenge) XOR key`, where `key` is
/// `SHA256(salted password)`. Its field count is written big-endian, as SAP's own client writes
/// it.
pub fn client_proof(
    method: &str,
    password: &str,
    d: &ServerData,
    client_challenge: &[u8],
) -> Result<Vec<u8>, String> {
    let key = sha256(&salted(method, password, d)?);
    let sig = hmac(&sha256(&key), &[&d.salt, &d.challenge, client_challenge]);
    let mut proof = [0u8; 32];
    for ((p, s), k) in proof.iter_mut().zip(sig).zip(key) {
        *p = s ^ k;
    }
    let mut list = 1i16.to_be_bytes().to_vec();
    list.push(32);
    list.extend_from_slice(&proof);
    Ok(list)
}

/// The proof a server that knows the password sends back for `method`:
/// `HMAC(HMAC(salted password, salt), client challenge ‖ salt ‖ server challenge)`.
pub fn server_proof(
    method: &str,
    password: &str,
    d: &ServerData,
    client_challenge: &[u8],
) -> Result<[u8; 32], String> {
    let server_key = hmac(&salted(method, password, d)?, &[&d.salt]);
    Ok(hmac(&server_key, &[client_challenge, &d.salt, &d.challenge]))
}

/// The server's proof in the authentication part of a connect reply (a field list: the
/// method's name, then a one-field list holding the proof), `None` when it carries none.
pub fn reply_proof<'a>(method: &str, b: &'a [u8]) -> Result<Option<&'a [u8]>, String> {
    let f = proto::parse_fields(b)?;
    let Some(i) = f.iter().position(|x| *x == method.as_bytes()) else {
        return Ok(None);
    };
    let Some(value) = f.get(i + 1) else {
        return Ok(None);
    };
    Ok(proto::parse_fields(value)?.first().copied())
}

/// Checks the server's proof of a connect reply's authentication part. `SCRAMPBKDF2SHA256`
/// needs it: a missing or wrong proof means the server does not know the password. SAP's own
/// client checks no proof for `SCRAMSHA256`, so neither does BIcraft.
pub fn check_server(
    method: &str,
    password: &str,
    d: &ServerData,
    client_challenge: &[u8],
    reply: Option<&[u8]>,
) -> Result<(), String> {
    if method != SCRAMPBKDF2SHA256 {
        return Ok(());
    }
    let got = match reply {
        Some(b) => reply_proof(method, b)?,
        None => None,
    };
    let got = got.ok_or("the server sent no proof that it knows the password")?;
    // the proof shows the server, it is no secret of the client: plain equality
    if got != server_proof(method, password, d, client_challenge)? {
        return Err("the server's proof is wrong: it does not know the password".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proofs_depend_on_every_input_and_hostile_server_data_is_refused() {
        let d = ServerData {
            salt: vec![1; 16],
            challenge: vec![2; 48],
            iterations: None,
        };
        let a = client_proof(SCRAMSHA256, "pw", &d, &[3; 64]).unwrap();
        assert_eq!(a.get(..3), Some(&[0, 1, 32][..]));
        assert_eq!(a.len(), 35);
        assert_ne!(a, client_proof(SCRAMSHA256, "pw2", &d, &[3; 64]).unwrap());
        assert_ne!(a, client_proof(SCRAMSHA256, "pw", &d, &[4; 64]).unwrap());
        let p = ServerData {
            iterations: Some(15_000),
            ..d.clone()
        };
        let b = client_proof(SCRAMPBKDF2SHA256, "pw", &p, &[3; 64]).unwrap();
        assert_ne!(a, b);
        assert_eq!(
            server_data(SCRAMPBKDF2SHA256, &server_data_fields(&p).unwrap()).unwrap(),
            p
        );
        assert_eq!(
            server_data(SCRAMSHA256, &server_data_fields(&d).unwrap()).unwrap(),
            d
        );
        // no iteration count, too many, none at all, an empty salt
        assert!(server_data(SCRAMPBKDF2SHA256, &server_data_fields(&d).unwrap()).is_err());
        for n in [0, MAX_ITERATIONS + 1] {
            let bad = ServerData {
                iterations: Some(n),
                ..d.clone()
            };
            assert!(server_data(SCRAMPBKDF2SHA256, &server_data_fields(&bad).unwrap()).is_err());
        }
        assert!(server_data(SCRAMSHA256, &proto::fields(&[b"", b"x"]).unwrap()).is_err());
        assert!(client_proof("PLAIN", "pw", &d, &[0; 64]).is_err());

        // the server's proof: right, wrong, missing, for another method's name
        let right = server_proof(SCRAMPBKDF2SHA256, "pw", &p, &[3; 64]).unwrap();
        let reply = |proof: &[u8]| {
            let inner = proto::fields(&[proof]).unwrap();
            proto::fields(&[SCRAMPBKDF2SHA256.as_bytes(), &inner]).unwrap()
        };
        let check = |r: Option<&[u8]>| check_server(SCRAMPBKDF2SHA256, "pw", &p, &[3; 64], r);
        assert!(check(Some(&reply(&right))).is_ok());
        assert!(check(Some(&reply(&[0x11; 32]))).is_err());
        assert!(check(None).is_err());
        let other = proto::fields(&[SCRAMSHA256.as_bytes(), &proto::fields(&[&right]).unwrap()]).unwrap();
        assert!(check(Some(&other)).is_err());
        assert_ne!(
            right,
            server_proof(SCRAMPBKDF2SHA256, "pw2", &p, &[3; 64]).unwrap()
        );
        assert!(check_server(SCRAMSHA256, "pw", &d, &[3; 64], None).is_ok());
        assert_ne!(client_challenge().unwrap(), client_challenge().unwrap());
    }
}
