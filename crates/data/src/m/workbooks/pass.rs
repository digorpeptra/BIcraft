//! Workbooks of Excel 97 to 2003 that are encrypted and open without asking: Excel encrypts one whose
//! structure alone is protected with a password of its own ([MS-XLS] 2.2.10 and 2.4.117, [MS-OFFCRYPTO] 2.3.5
//! and 2.3.6).
//!
//! Role: parse excel (legacy)

use super::{Wrong, u16_at, u32_at};
use crate::crypt::{Rc4, md5, sha1};

/// The password Excel uses when nobody gave one, which its specification publishes.
const DEFAULT: &str = "VelvetSweatshop";
/// The bytes one key is for.
const BLOCK: usize = 1024;

const BOF: u16 = 0x0809;
const EOF: u16 = 0x000A;
const FILE_PASS: u16 = 0x002F;
const BOUND_SHEET: u16 = 0x0085;

/// How the keys of a stream are made.
enum Keys {
    /// RC4 of 40 bits.
    Rc4 { password: [u8; 5] },
    /// RC4 through the system's library, a key of so many bytes.
    Api { password: [u8; 20], bytes: usize },
}

impl Keys {
    fn block(&self, n: u32) -> Vec<u8> {
        match self {
            Keys::Rc4 { password } => md5(&[password, &n.to_le_bytes()]).to_vec(),
            Keys::Api { password, bytes } => {
                let digest = sha1(&[password, &n.to_le_bytes()]);
                let mut key = digest.get(..*bytes).unwrap_or_default().to_vec();
                // a key of 40 bits is one of 128 whose others are 0
                if *bytes == 5 {
                    key.resize(16, 0);
                }
                key
            }
        }
    }

    /// Whether the password made them: `check` decrypted has `digest`, decrypted too, for its digest.
    fn open(&self, check: &[u8], digest: &[u8]) -> bool {
        let Some(mut stream) = Rc4::new(&self.block(0)) else {
            return false;
        };
        let (mut check, mut digest) = (check.to_vec(), digest.to_vec());
        stream.apply(&mut check);
        stream.apply(&mut digest);
        match self {
            Keys::Rc4 { .. } => md5(&[&check]).as_slice() == digest,
            Keys::Api { .. } => sha1(&[&check]).as_slice() == digest,
        }
    }
}

/// The keys of the record `b` that says how the stream is encrypted, when the default password opens it.
fn keys(b: &[u8]) -> Option<Keys> {
    let password: Vec<u8> = DEFAULT.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let (kind, major, minor) = (u16_at(b, 0)?, u16_at(b, 2)?, u16_at(b, 4)?);
    let part = |at: usize, len: usize| b.get(at..at.checked_add(len)?);
    let (made, check, digest) = match (kind, major, minor) {
        (1, 1, 1) => {
            let salt = part(6, 16)?;
            let first = md5(&[&password]);
            let mixed = [first.get(..5)?, salt].concat().repeat(16);
            let password = <[u8; 5]>::try_from(md5(&[&mixed]).get(..5)?).ok()?;
            (Keys::Rc4 { password }, part(22, 16)?, part(38, 16)?)
        }
        (1, 2..=4, 2) => {
            let header = usize::try_from(u32_at(b, 10)?).ok()?;
            let bits = u32_at(b, 14 + 16)?;
            let bytes = match bits {
                0 => 5,
                40..=128 if bits % 8 == 0 => usize::try_from(bits / 8).ok()?,
                _ => return None,
            };
            let at = header.checked_add(14)?;
            let salt = part(at.checked_add(4)?, 16)?;
            let password = sha1(&[salt, &password]);
            let digest = part(at.checked_add(40)?, 20)?;
            (
                Keys::Api { password, bytes },
                part(at.checked_add(20)?, 16)?,
                digest,
            )
        }
        // the older way, by exclusive or
        _ => return None,
    };
    made.open(check, digest).then_some(made)
}

/// Decrypts the stream `data` when it is encrypted; refused when that takes a password.
pub(super) fn opened(data: &mut [u8]) -> Result<(), Wrong> {
    // where the record that says so is, among the first of the workbook
    let (mut at, mut found) = (0usize, None);
    while let (Some(kind), Some(len)) = (u16_at(data, at), u16_at(data, at.saturating_add(2))) {
        let from = at.saturating_add(4);
        let to = from.saturating_add(usize::from(len));
        match kind {
            FILE_PASS => {
                let keys = data.get(from..to).and_then(keys).ok_or(Wrong::Locked)?;
                found = Some((keys, to));
                break;
            }
            EOF | BOUND_SHEET => break,
            _ => at = to,
        }
    }
    let Some((keys, mut at)) = found else {
        return Ok(());
    };
    let mut stream: Option<(usize, Rc4, usize)> = None;
    while let (Some(kind), Some(len)) = (u16_at(data, at), u16_at(data, at.saturating_add(2))) {
        let from = at.saturating_add(4);
        let to = from.saturating_add(usize::from(len));
        // some records are in clear, and so is where a sheet's records start
        let from = match kind {
            BOF | FILE_PASS | 0x00E1 | 0x0138 | 0x0194..=0x0196 => to,
            BOUND_SHEET => from.saturating_add(4).min(to),
            _ => from,
        };
        for i in from..to {
            let block = i / BLOCK;
            if stream.as_ref().is_none_or(|(of, ..)| *of != block) {
                let n = u32::try_from(block).map_err(|_| Wrong::Locked)?;
                stream = Rc4::new(&keys.block(n)).map(|k| (block, k, 0));
            }
            // the bytes in clear use up the key as the others do
            let (Some((_, key, used)), Some(b)) = (&mut stream, data.get_mut(i)) else {
                return Ok(());
            };
            while *used < i % BLOCK {
                key.next();
                *used += 1;
            }
            *b ^= key.next();
            *used += 1;
        }
        at = to;
    }
    Ok(())
}
