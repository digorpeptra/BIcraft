//! The ciphers of documents that are encrypted and open without a password: RC4 and AES in CBC mode, with
//! the digests their keys are made from. Nothing here protects anything: it only reads.
//!
//! Role: parse pdf excel (legacy)

use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use sha2::Digest;

/// The key stream of RC4.
pub(crate) struct Rc4 {
    state: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    /// `None` for an empty key.
    pub(crate) fn new(key: &[u8]) -> Option<Self> {
        let mut state = [0u8; 256];
        for (i, s) in (0..=255u8).zip(state.iter_mut()) {
            *s = i;
        }
        let mut j = 0u8;
        for (i, k) in (0..256usize).zip(key.iter().cycle()) {
            let s = *state.get(i)?;
            j = j.wrapping_add(s).wrapping_add(*k);
            state.swap(i, usize::from(j));
        }
        (!key.is_empty()).then_some(Rc4 { state, i: 0, j: 0 })
    }

    fn at(&self, i: u8) -> u8 {
        self.state.get(usize::from(i)).copied().unwrap_or(0)
    }

    /// The next byte of the key stream.
    pub(crate) fn next(&mut self) -> u8 {
        self.i = self.i.wrapping_add(1);
        self.j = self.j.wrapping_add(self.at(self.i));
        self.state.swap(usize::from(self.i), usize::from(self.j));
        self.at(self.at(self.i).wrapping_add(self.at(self.j)))
    }

    /// `data` encrypted, or decrypted.
    pub(crate) fn apply(&mut self, data: &mut [u8]) {
        for b in data {
            *b ^= self.next();
        }
    }
}

pub(crate) fn md5(parts: &[&[u8]]) -> [u8; 16] {
    let mut c = md5::Context::new();
    for p in parts {
        c.consume(p);
    }
    c.compute().0
}

pub(crate) fn sha1(parts: &[&[u8]]) -> [u8; 20] {
    let mut h = sha1::Sha1::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

/// SHA-256, SHA-384 or SHA-512, by the length of its digest in bytes.
pub(crate) fn sha2(bytes: usize, parts: &[&[u8]]) -> Vec<u8> {
    fn of<D: Digest>(parts: &[&[u8]]) -> Vec<u8> {
        let mut h = D::new();
        for p in parts {
            h.update(p);
        }
        h.finalize().to_vec()
    }
    match bytes {
        32 => of::<sha2::Sha256>(parts),
        48 => of::<sha2::Sha384>(parts),
        _ => of::<sha2::Sha512>(parts),
    }
}

/// AES with a key of 128, 192 or 256 bits.
enum Aes {
    K128(Box<aes::Aes128>),
    K192(Box<aes::Aes192>),
    K256(Box<aes::Aes256>),
}

impl Aes {
    fn new(key: &[u8]) -> Option<Self> {
        Some(match key.len() {
            16 => Aes::K128(Box::new(aes::Aes128::new_from_slice(key).ok()?)),
            24 => Aes::K192(Box::new(aes::Aes192::new_from_slice(key).ok()?)),
            32 => Aes::K256(Box::new(aes::Aes256::new_from_slice(key).ok()?)),
            _ => return None,
        })
    }
}

/// `data` decrypted in CBC mode, the bytes after its last whole block left out; `None` for a key or a first
/// vector of another length.
pub(crate) fn cbc_decrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let (cipher, mut last) = (Aes::new(key)?, <[u8; 16]>::try_from(iv).ok()?);
    let mut out = Vec::with_capacity(data.len());
    for block in data.as_chunks::<16>().0 {
        let mut b = aes::Block::from(*block);
        match &cipher {
            Aes::K128(c) => c.decrypt_block(&mut b),
            Aes::K192(c) => c.decrypt_block(&mut b),
            Aes::K256(c) => c.decrypt_block(&mut b),
        }
        out.extend(b.iter().zip(last).map(|(x, y)| x ^ y));
        last = *block;
    }
    Some(out)
}

/// `data`, of whole blocks, encrypted in CBC mode: a step of some keys.
pub(crate) fn cbc_encrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let (cipher, mut last) = (Aes::new(key)?, <[u8; 16]>::try_from(iv).ok()?);
    let mut out = Vec::with_capacity(data.len());
    for block in data.as_chunks::<16>().0 {
        for (x, y) in last.iter_mut().zip(block) {
            *x ^= y;
        }
        let mut b = aes::Block::from(last);
        match &cipher {
            Aes::K128(c) => c.encrypt_block(&mut b),
            Aes::K192(c) => c.encrypt_block(&mut b),
            Aes::K256(c) => c.encrypt_block(&mut b),
        }
        last = b.into();
        out.extend(last);
    }
    Some(out)
}
