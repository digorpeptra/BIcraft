//! Files encrypted with an empty password, which open without asking (ISO 32000-1 §7.6; ISO 32000-2 §7.6.4 for
//! revision 6): the file's key, and its streams and strings decrypted.
//!
//! Role: parse pdf (legacy)

use super::object::{Dict, Obj, get};
use super::{PdfError, R};
use crate::crypt::{Rc4, cbc_decrypt, cbc_encrypt, md5, sha2};

/// What a password shorter than 32 bytes is completed with (§7.6.3.3, Algorithm 2).
const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08, 0x2E,
    0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    None,
    Rc4,
    /// AES with a key for each object.
    Aes,
    /// AES with the file's key of 256 bits.
    Aes256,
}

/// How a file is decrypted.
#[derive(Debug, Clone)]
pub(crate) struct Crypt {
    key: Vec<u8>,
    streams: Method,
    strings: Method,
}

fn unsupported<T>(what: impl Into<String>) -> R<T> {
    Err(PdfError::Unsupported(what.into()))
}

fn text(d: &Dict, key: &[u8]) -> Vec<u8> {
    match get(d, key) {
        Some(Obj::Str(s)) => s.clone(),
        _ => Vec::new(),
    }
}

impl Crypt {
    /// From the encryption dictionary `d`, its values resolved, and the first of the file's two identifiers;
    /// refused when it asks for a password.
    pub(crate) fn open(d: &Dict, id: &[u8]) -> R<Crypt> {
        let int = |k: &[u8]| get(d, k).and_then(Obj::int);
        if get(d, b"Filter").and_then(Obj::name) != Some(b"Standard") {
            return unsupported(
                "the PDF is protected by a certificate or a program of its own, which BIcraft does not read",
            );
        }
        let (v, r) = (int(b"V").unwrap_or(0), int(b"R").unwrap_or(0));
        let (streams, strings) = match v {
            1 | 2 => (Method::Rc4, Method::Rc4),
            4 | 5 => (method(d, b"StmF")?, method(d, b"StrF")?),
            _ => {
                return unsupported(format!(
                    "the PDF is encrypted in a way BIcraft does not read (version {v})"
                ));
            }
        };
        let key = match r {
            2..=4 => key_of_rc4(d, id, (v, r)),
            5 | 6 => key_of_aes256(d, r),
            _ => {
                return unsupported(format!(
                    "the PDF is encrypted in a way BIcraft does not read (revision {r})"
                ));
            }
        };
        match key {
            Some(key) => Ok(Crypt {
                key,
                streams,
                strings,
            }),
            None => {
                unsupported("the PDF is protected by a password: save it without the password to read it")
            }
        }
    }

    pub(crate) fn stream(&self, data: &[u8], of: (u32, u16)) -> R<Vec<u8>> {
        self.decrypt(self.streams, data, of)
    }

    /// Decrypts the strings in `o`, an object of the file itself numbered `of`.
    pub(crate) fn object(&self, o: &mut Obj, of: (u32, u16)) {
        match o {
            Obj::Str(s) => {
                if let Ok(plain) = self.decrypt(self.strings, s, of) {
                    *s = plain;
                }
            }
            // (as deep as the parser goes)
            Obj::Array(a) => a.iter_mut().for_each(|o| self.object(o, of)),
            Obj::Dict(d) | Obj::Stream(d, _, _) => d.iter_mut().for_each(|(_, o)| self.object(o, of)),
            _ => {}
        }
    }

    fn decrypt(&self, method: Method, data: &[u8], (num, gen_): (u32, u16)) -> R<Vec<u8>> {
        // the object's key (Algorithm 1)
        let own = |salt: &[u8]| {
            let [a, b, c, _] = num.to_le_bytes();
            let k = md5(&[&self.key, &[a, b, c], &gen_.to_le_bytes(), salt]);
            let n = self.key.len().saturating_add(5).min(16);
            k.get(..n).unwrap_or_default().to_vec()
        };
        let aes = |key: &[u8]| {
            let (iv, body) = data.split_at_checked(16).unwrap_or_default();
            let mut out = cbc_decrypt(key, iv, body).unwrap_or_default();
            // the last block ends with as many bytes as it lacked, each their number
            let pad = out.last().map_or(0, |n| usize::from(*n));
            if (1..=16).contains(&pad) {
                out.truncate(out.len().saturating_sub(pad));
            }
            out
        };
        Ok(match method {
            Method::None => data.to_vec(),
            Method::Rc4 => {
                let mut out = data.to_vec();
                if let Some(mut c) = Rc4::new(&own(b"")) {
                    c.apply(&mut out);
                }
                out
            }
            Method::Aes => aes(&own(b"sAlT")),
            Method::Aes256 => aes(&self.key),
        })
    }
}

/// The method of the crypt filter that the entry `of` names (§7.6.5).
fn method(d: &Dict, of: &[u8]) -> R<Method> {
    let name = get(d, of).and_then(Obj::name).unwrap_or(b"Identity");
    if name == b"Identity" {
        return Ok(Method::None);
    }
    let filters = get(d, b"CF").and_then(Obj::dict);
    let filter = filters.and_then(|f| get(f, name)).and_then(Obj::dict);
    match filter.and_then(|f| get(f, b"CFM")).and_then(Obj::name) {
        None | Some(b"None") => Ok(Method::None),
        Some(b"V2") => Ok(Method::Rc4),
        Some(b"AESV2") => Ok(Method::Aes),
        Some(b"AESV3") => Ok(Method::Aes256),
        Some(other) => unsupported(format!(
            "the PDF is encrypted with {}, which BIcraft does not read",
            String::from_utf8_lossy(other)
        )),
    }
}

/// The file's key for an empty user password (Algorithm 2), `None` when that is not the password (6 and 7).
fn key_of_rc4(d: &Dict, id: &[u8], (v, r): (i64, i64)) -> Option<Vec<u8>> {
    let (owner, user) = (text(d, b"O"), text(d, b"U"));
    let bits = get(d, b"Length").and_then(Obj::int).unwrap_or(40);
    let n = match (v, usize::try_from(bits / 8)) {
        (1, _) => 5,
        // the length its crypt filter gives is not always in bits: all have 128
        (4, _) => 16,
        (_, Ok(n)) if (5..=16).contains(&n) => n,
        _ => return None,
    };
    // the permissions, 32 bits that some files write without their sign
    let p = get(d, b"P").and_then(Obj::int).unwrap_or(0).to_le_bytes();
    let plain = get(d, b"EncryptMetadata") == Some(&Obj::Bool(false)) && r >= 4;
    let marks: &[u8] = if plain { &[0xFF; 4] } else { &[] };
    let mut key = md5(&[&PAD, owner.get(..32)?, p.get(..4)?, id, marks]);
    if r >= 3 {
        for _ in 0..50 {
            key = md5(&[key.get(..n)?]);
        }
    }
    let key = key.get(..n)?.to_vec();
    let mut check = if r == 2 {
        PAD.to_vec()
    } else {
        md5(&[&PAD, id]).to_vec()
    };
    let rounds: u8 = if r == 2 { 1 } else { 20 };
    for i in 0..rounds {
        let turned: Vec<u8> = key.iter().map(|b| b ^ i).collect();
        Rc4::new(&turned)?.apply(&mut check);
    }
    (user.get(..check.len())? == check).then_some(key)
}

/// The same with a key of 256 bits (ISO 32000-2, Algorithm 2.A).
fn key_of_aes256(d: &Dict, r: i64) -> Option<Vec<u8>> {
    let (user, sealed) = (text(d, b"U"), text(d, b"UE"));
    let (check, salts) = (user.get(..32)?, user.get(32..48)?);
    let (first, second) = salts.split_at(8);
    let digest = |salt: &[u8]| match r {
        5 => Some(sha2(32, &[salt])),
        _ => hardened(salt),
    };
    if digest(first)? != check {
        return None;
    }
    cbc_decrypt(&digest(second)?, &[0; 16], sealed.get(..32)?)
}

/// The digest of an empty password and `salt` (Algorithm 2.B).
fn hardened(salt: &[u8]) -> Option<Vec<u8>> {
    let mut k = sha2(32, &[salt]);
    let mut round = 0usize;
    loop {
        let e = cbc_encrypt(k.get(..16)?, k.get(16..32)?, &k.repeat(64))?;
        // the first 16 bytes as a number, modulo 3: 256 is 1 modulo 3
        let sum: u32 = e.iter().take(16).map(|b| u32::from(*b)).sum();
        k = sha2([32, 48, 64].get(usize::try_from(sum % 3).ok()?).copied()?, &[&e]);
        round += 1;
        // (a digest ends within some 256 rounds more)
        if round >= 64 && usize::from(*e.last()?) + 32 <= round {
            k.truncate(32);
            return Some(k);
        }
        if round > 1_000 {
            return None;
        }
    }
}
