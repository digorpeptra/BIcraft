//! The files this user's sessions checked whole, for `BICRAFT_CHECK_LATER=known` ([`super::part`]): a file that has
//! not changed since answers at once, and is checked again behind.
//! Role: cache pbix (incremental)
//!
//! - **What is kept** of a file: its length, the time it was written and the system's own mark of it, the place and the
//!   CRC-32 of its `DataModel`, and the CRC-32 of each piece of it as the check found them, 4 bytes for 64 KiB; and where its chunks start, 48 bytes for
//!   2 MiB, which spares the opening a read of the disk for each. Its path
//!   is in a digest alone, and nothing of its content is kept.
//! - **What it is used for**: every piece read must have the CRC-32 kept. So a file damaged where an answer reads gives
//!   an error, as it does without the setting; one damaged elsewhere answers until the check behind meets the damage.
//! - **Where**: `checked-files` in this user's cache folder ([`crate::kept_here`]), which nobody else may write in. A record has a SHA-256 of its own; one that does not match, or is of
//!   another file, says nothing and the file is checked first.
//! - **What it does not stop**: a program of this user that writes both the file and the record. Such a program can as
//!   well write a file whose own CRC-32 is right.

use std::io::Read as _;
use std::path::PathBuf;

use aws_lc_rs::digest::{SHA256, digest};
use bicraft_opc::Deferred;

use crate::kept_here::{Home, Kind, private, used};

const MAGIC: &[u8; 8] = b"BCCHKD\x00\x01";
/// Most bytes of a record: the pieces of a part of 256 GiB.
const MAX_FILE: u64 = 17 << 20;

/// Where the record of a file is, and what it must say for the file to be the one that was checked.
#[derive(Debug)]
pub(super) struct Known {
    path: PathBuf,
    of: [u8; 32],
    home: Home,
}

/// What a check found.
#[derive(Debug)]
pub(super) struct Found {
    /// The CRC-32 of each piece.
    pub pieces: Vec<u32>,
    /// Where the chunks are ([`bicraft_xpress9::RangedDataModel::heads`]); empty: not known.
    pub heads: Vec<u8>,
}

fn sha(bytes: &[u8]) -> Option<[u8; 32]> {
    digest(&SHA256, bytes).as_ref().try_into().ok()
}

impl Known {
    /// The record of the file `at` is in, in `home`; `None`: nothing is kept of it.
    pub fn of(at: &Deferred, home: &Home) -> Option<Known> {
        let dir = home.dir(Kind::CheckedFiles)?;
        let (path, state) = at.source.identity()?;
        let path = std::fs::canonicalize(path).ok()?;
        let name = sha(path.as_os_str().as_encoded_bytes())?;
        let name: String = name.iter().map(|b| format!("{b:02x}")).collect();
        let place = format!("{state}|{}|{}|{}", at.data_offset, at.size, at.crc32);
        Some(Known {
            path: Kind::CheckedFiles.file(&dir, &name),
            of: sha(place.as_bytes())?,
            home: home.clone(),
        })
    }

    /// What was found of the `n` pieces of the part, when the file is the one that was checked.
    pub fn read(&self, n: usize) -> Option<Found> {
        if !private(self.path.parent()?) {
            return None;
        }
        let mut bytes = Vec::new();
        let file = std::fs::File::open(&self.path).ok()?;
        file.take(MAX_FILE).read_to_end(&mut bytes).ok()?;
        let found = Self::parse(&bytes, &self.of, n)?;
        used(&self.path);
        Some(found)
    }

    /// What the record `bytes` says of the `n` pieces of the file that `of` names.
    pub fn parse(bytes: &[u8], of: &[u8; 32], n: usize) -> Option<Found> {
        let (sum, rest) = bytes.strip_prefix(MAGIC.as_slice())?.split_at_checked(32)?;
        let (its, found) = rest.split_at_checked(32)?;
        let (pieces, heads) = found.split_at_checked(n.checked_mul(4)?)?;
        if sha(rest)? != sum || its != of {
            return None;
        }
        let pieces = pieces.as_chunks::<4>().0.iter();
        Some(Found {
            pieces: pieces.map(|p| u32::from_le_bytes(*p)).collect(),
            heads: heads.to_vec(),
        })
    }

    /// Keeps what a check of the whole part found right. Nothing is said when it cannot: the file is checked
    /// first the next time.
    pub fn write(&self, pieces: impl Iterator<Item = u32>, heads: &[u8]) -> Option<()> {
        self.home.ready(Kind::CheckedFiles, self.path.parent()?)?;
        let mut rest = self.of.to_vec();
        pieces.for_each(|p| rest.extend_from_slice(&p.to_le_bytes()));
        rest.extend_from_slice(heads);
        let file = record(&rest)?;
        bicraft_env::files::replace_private(&self.path, &file).ok()?;
        self.home.tidy(Kind::CheckedFiles, &self.path);
        Some(())
    }

    /// The file is not what the record says.
    pub fn forget(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A record that holds `rest`.
fn record(rest: &[u8]) -> Option<Vec<u8>> {
    Some([MAGIC.as_slice(), &sha(rest)?, rest].concat())
}

/// The fuzzers' entry ([`crate::fuzz`]): `data` as the record of a file of three pieces, then as what a record with a
/// right SHA-256 holds.
pub(crate) fn fuzz(data: &[u8]) {
    let of = [7; 32];
    let made = record(&[of.as_slice(), data].concat()).unwrap_or_default();
    for bytes in [data, &made] {
        if let Some(found) = Known::parse(bytes, &of, 3) {
            assert_eq!(found.pieces.len(), 3);
        }
    }
}
