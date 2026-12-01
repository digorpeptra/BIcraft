//! The `DataMashup` part of a PBIX or PBIT: the Power Query document of a model whose queries are
//! not (only) in the model ([MS-QDEFF], the public Power Query data mashup format;
//! docs/formats/pbix-package.md, "Mashup").
//!
//! The part is a little-endian `u32` version (0), then four blocks, each a `u32` length and its
//! bytes: the package parts (a ZIP holding `Formulas/Section1.m`, the section document of the
//! queries, and `Config/Package.xml`), the permissions (XML), the metadata, and the permission
//! bindings (a checksum of the blocks before it, protected for the machine that wrote it, which
//! this module keeps as is). The metadata is a `u32` version (0), then the metadata XML and a
//! content ZIP, each length-prefixed the same way. Bytes after the last block are kept.
//!
//! Input is hostile: every length is checked against the bytes left, nothing is allocated from
//! a length before it was checked.

use std::fmt;

/// The blocks of a `DataMashup` part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataMashup {
    /// The package parts: a ZIP (OPC) holding `Formulas/Section1.m`.
    pub package: Vec<u8>,
    /// The permissions XML.
    pub permissions: Vec<u8>,
    /// The metadata block (see [`MashupMetadata`]).
    pub metadata: Vec<u8>,
    /// The permission bindings, kept as read.
    pub bindings: Vec<u8>,
    /// Bytes after the four blocks, kept as read.
    pub tail: Vec<u8>,
}

/// The metadata block of a `DataMashup`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MashupMetadata {
    /// The metadata XML (the queries' load settings).
    pub xml: Vec<u8>,
    /// The metadata content: a ZIP (OPC).
    pub content: Vec<u8>,
    /// Bytes after the content, kept as read.
    pub tail: Vec<u8>,
}

/// Why a `DataMashup` does not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MashupError(String);

impl fmt::Display for MashupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DataMashup: {}", self.0)
    }
}

impl std::error::Error for MashupError {}

/// Reads length-prefixed blocks from a byte slice.
struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn u32(&mut self, what: &str) -> Result<u32, MashupError> {
        let (head, rest) = self
            .rest
            .split_first_chunk::<4>()
            .ok_or_else(|| MashupError(format!("the part ends before {what}")))?;
        self.rest = rest;
        Ok(u32::from_le_bytes(*head))
    }

    fn block(&mut self, what: &str) -> Result<&'a [u8], MashupError> {
        let len = usize::try_from(self.u32(what)?).map_err(|_| MashupError(format!("{what} is too long")))?;
        if len > self.rest.len() {
            return Err(MashupError(format!(
                "{what} is said to be {len} bytes, but {} are left",
                self.rest.len()
            )));
        }
        let (block, rest) = self.rest.split_at(len);
        self.rest = rest;
        Ok(block)
    }
}

fn push_block(out: &mut Vec<u8>, block: &[u8], what: &str) -> Result<(), MashupError> {
    let len = u32::try_from(block.len()).map_err(|_| MashupError(format!("{what} is over 4 GiB")))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(block);
    Ok(())
}

impl DataMashup {
    /// Reads a `DataMashup` part. A version other than 0 is refused.
    pub fn read(bytes: &[u8]) -> Result<Self, MashupError> {
        let mut r = Reader { rest: bytes };
        let version = r.u32("the version")?;
        if version != 0 {
            return Err(MashupError(format!("version {version} (0 expected)")));
        }
        let package = r.block("the package parts")?.to_vec();
        let permissions = r.block("the permissions")?.to_vec();
        let metadata = r.block("the metadata")?.to_vec();
        let bindings = r.block("the permission bindings")?.to_vec();
        Ok(DataMashup {
            package,
            permissions,
            metadata,
            bindings,
            tail: r.rest.to_vec(),
        })
    }

    /// The part's bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>, MashupError> {
        let mut out = Vec::with_capacity(
            20usize
                .saturating_add(self.package.len())
                .saturating_add(self.permissions.len())
                .saturating_add(self.metadata.len())
                .saturating_add(self.bindings.len())
                .saturating_add(self.tail.len()),
        );
        out.extend_from_slice(&0u32.to_le_bytes());
        push_block(&mut out, &self.package, "the package parts")?;
        push_block(&mut out, &self.permissions, "the permissions")?;
        push_block(&mut out, &self.metadata, "the metadata")?;
        push_block(&mut out, &self.bindings, "the permission bindings")?;
        out.extend_from_slice(&self.tail);
        Ok(out)
    }
}

impl MashupMetadata {
    /// Reads the metadata block of a [`DataMashup`]. A version other than 0 is refused.
    pub fn read(bytes: &[u8]) -> Result<Self, MashupError> {
        let mut r = Reader { rest: bytes };
        let version = r.u32("the metadata version")?;
        if version != 0 {
            return Err(MashupError(format!("metadata version {version} (0 expected)")));
        }
        let xml = r.block("the metadata XML")?.to_vec();
        let content = r.block("the metadata content")?.to_vec();
        Ok(MashupMetadata {
            xml,
            content,
            tail: r.rest.to_vec(),
        })
    }

    /// The block's bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>, MashupError> {
        let mut out = Vec::with_capacity(
            12usize
                .saturating_add(self.xml.len())
                .saturating_add(self.content.len())
                .saturating_add(self.tail.len()),
        );
        out.extend_from_slice(&0u32.to_le_bytes());
        push_block(&mut out, &self.xml, "the metadata XML")?;
        push_block(&mut out, &self.content, "the metadata content")?;
        out.extend_from_slice(&self.tail);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_round_trip_and_bad_lengths_are_errors() {
        let meta = MashupMetadata {
            xml: b"<LocalPackageMetadataFile/>".to_vec(),
            content: b"PK".to_vec(),
            tail: vec![],
        };
        let m = DataMashup {
            package: b"PK\x03\x04zip".to_vec(),
            permissions: b"<PermissionList/>".to_vec(),
            metadata: meta.to_bytes().unwrap(),
            bindings: vec![1, 2, 3],
            tail: vec![9],
        };
        let bytes = m.to_bytes().unwrap();
        let back = DataMashup::read(&bytes).unwrap();
        assert_eq!(back, m);
        assert_eq!(MashupMetadata::read(&back.metadata).unwrap(), meta);
        // a cut inside the blocks is an error, never a panic (the last byte is the tail)
        for n in 0..bytes.len() - 1 {
            assert!(DataMashup::read(bytes.get(..n).unwrap()).is_err(), "{n}");
        }
        let mut wrong = bytes.clone();
        wrong[0] = 1;
        assert!(DataMashup::read(&wrong).is_err());
        let mut huge = bytes;
        huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(DataMashup::read(&huge).is_err());
    }
}
