//! The database header (page 0): the engine name, the format version, and whether the file is
//! encrypted or has a password (`docs/formats/access.md`, *Header*).
//!
//! Role: validate access

use crate::{Error, Result, malformed};

/// The size of a Jet 4 and ACE page.
pub(crate) const PAGE_SIZE: usize = 4096;

/// The format version byte at offset 20.
const OFFSET_VERSION: usize = 20;
/// Where the masked part of the header starts.
const OFFSET_MASKED: usize = 24;
/// The database encoding key (zero when the pages are not encoded).
const OFFSET_ENCODING_KEY: usize = 62;
/// The database password, 40 bytes.
const OFFSET_PASSWORD: usize = 66;
const PASSWORD_LEN: usize = 40;
/// The creation date (a double) from which the password's own mask is made.
const OFFSET_DATE: usize = 114;

/// The fixed mask the bytes from [`OFFSET_MASKED`] are XORed with (an interoperability
/// constant; Jackcess `JetFormat.BASE_HEADER_MASK`).
const HEADER_MASK: [u8; 128] = [
    0xB5, 0x6F, 0x03, 0x62, 0x61, 0x08, 0xC2, 0x55, 0xEB, 0xA9, 0x67, 0x72, //
    0x43, 0x3F, 0x00, 0x9C, 0x7A, 0x9F, 0x90, 0xFF, 0x80, 0x9A, 0x31, 0xC5, //
    0x79, 0xBA, 0xED, 0x30, 0xBC, 0xDF, 0xCC, 0x9D, 0x63, 0xD9, 0xE4, 0xC3, //
    0x7B, 0x42, 0xFB, 0x8A, 0xBC, 0x4E, 0x86, 0xFB, 0xEC, 0x37, 0x5D, 0x44, //
    0x9C, 0xFA, 0xC6, 0x5E, 0x28, 0xE6, 0x13, 0xB6, 0x8A, 0x60, 0x54, 0x94, //
    0x7B, 0x36, 0xF5, 0x72, 0xDF, 0xB1, 0x77, 0xF4, 0x13, 0x43, 0xCF, 0xAF, //
    0xB1, 0x33, 0x34, 0x61, 0x79, 0x5B, 0x92, 0xB5, 0x7C, 0x2A, 0x05, 0xF1, //
    0x7C, 0x99, 0x01, 0x1B, 0x98, 0xFD, 0x12, 0x4F, 0x4A, 0x94, 0x6C, 0x3E, //
    0x60, 0x26, 0x5F, 0x95, 0xF8, 0xD0, 0x89, 0x24, 0x85, 0x67, 0xC6, 0x1F, //
    0x27, 0x44, 0xD2, 0xEE, 0xCF, 0x65, 0xED, 0xFF, 0x07, 0xC7, 0x46, 0xA1, //
    0x78, 0x16, 0x0C, 0xED, 0xE9, 0x2D, 0x62, 0xD4,
];

/// A file format this reader reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Jet 4: Access 2000 to 2003 `.mdb` files.
    Jet4,
    /// ACE: Access 2007 and later `.accdb` files, with the version byte (2 for 2007, 3 for
    /// 2010, 5 for 2016, 6 for 2019).
    Ace(u8),
}

/// Checks page 0 and gives the format, or why the file is not read.
pub(crate) fn check(bytes: &[u8]) -> Result<Format> {
    let Some(page) = bytes.get(..PAGE_SIZE) else {
        return malformed("the file is shorter than one page");
    };
    let engine = page.get(4..19).unwrap_or_default();
    let jet = engine == b"Standard Jet DB";
    let ace = engine == b"Standard ACE DB";
    if page.get(..4) != Some(&[0, 1, 0, 0][..]) || !(jet || ace) {
        if engine == b"MSISAM Database" {
            return Err(Error::Unsupported(
                "MSISAM (Microsoft Money) databases are not read".into(),
            ));
        }
        return malformed("the file does not start with an Access database header");
    }
    let version = page.get(OFFSET_VERSION).copied().unwrap_or_default();
    let format = match version {
        0 => {
            return Err(Error::Unsupported(
                "Jet 3 databases (Access 97 and earlier) are not read".into(),
            ));
        }
        1 => Format::Jet4,
        v => Format::Ace(v),
    };
    let mut header = [0u8; HEADER_MASK.len()];
    for (i, (h, m)) in header.iter_mut().zip(HEADER_MASK).enumerate() {
        *h = page.get(OFFSET_MASKED + i).copied().unwrap_or_default() ^ m;
    }
    let field = |offset: usize, len: usize| {
        header
            .get(offset - OFFSET_MASKED..offset - OFFSET_MASKED + len)
            .unwrap_or_default()
    };
    if field(OFFSET_ENCODING_KEY, 4).iter().any(|b| *b != 0) {
        return Err(Error::Unsupported(
            "the database is encrypted (encoded, or protected by a password); BIcraft reads \
             only unencrypted Access databases"
                .into(),
        ));
    }
    // the password is masked again with the creation date's whole days
    let date = f64::from_le_bytes(field(OFFSET_DATE, 8).try_into().unwrap_or_default());
    let date_mask = (date as i32).to_le_bytes();
    let password = field(OFFSET_PASSWORD, PASSWORD_LEN);
    let has_password = password
        .iter()
        .zip(date_mask.iter().cycle())
        .any(|(p, m)| p ^ m != 0);
    if has_password {
        return Err(Error::Unsupported(
            "the database is protected by a password; BIcraft reads only databases without one".into(),
        ));
    }
    Ok(format)
}
