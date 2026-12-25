//! The compatibility level of the database a backup holds, in its database object document
//! (`<id>.<version>.db.xml`, element `Database/CompatibilityLevel`; `docs/formats/datamodel-fresh.md`):
//! `metadata.sqlitedb` does not hold it.
//!
//! Role: read abf

use crate::text::{decode_xml, detect_encoding, encode};
use crate::xml::{self, Element};
use crate::{Abf, AbfWriter, Error, FileEntry, StreamedIndex};

const PART: &str = "database document";
/// The document is a few kilobytes; a larger file is not one.
const MAX_BYTES: usize = 1 << 20;

fn entry(files: &[FileEntry]) -> Option<&FileEntry> {
    files.iter().find(|f| {
        let name = f.name().to_ascii_lowercase();
        name.ends_with(".db.xml") && !f.compressed && f.size <= MAX_BYTES
    })
}

/// The element of the level, anywhere above [`xml::MAX_DEPTH`].
fn level(e: &Element) -> Option<&Element> {
    e.child("ObjectDefinition")?
        .child("Database")?
        .child("CompatibilityLevel")
}

/// The compatibility level a database document says.
pub fn compatibility_level(document: &[u8]) -> Option<u32> {
    let doc = decode_xml(document, PART).ok()?;
    level(&xml::parse(&doc, PART).ok()?)?.text.trim().parse().ok()
}

impl Abf<'_> {
    /// The database document, for [`compatibility_level`].
    pub fn database_entry(&self) -> Option<&FileEntry> {
        entry(self.files())
    }

    /// The database's compatibility level; `None` when the backup says none.
    pub fn compatibility_level(&self) -> Option<u32> {
        compatibility_level(self.data(entry(self.files())?)?)
    }
}

impl StreamedIndex {
    /// The database document, for [`compatibility_level`].
    pub fn database_entry(&self) -> Option<&FileEntry> {
        entry(&self.files)
    }
}

impl AbfWriter<'_> {
    /// Raises the compatibility level of the database `abf` (the backup this writer is of) to `to`.
    /// A backup that says none, or as much, stays as it is: a database's level never goes down.
    pub fn raise_compatibility_level(&mut self, abf: &Abf<'_>, to: u32) -> Result<(), Error> {
        let Some(file) = entry(abf.files()) else {
            return Ok(());
        };
        let document = abf.data(file).ok_or(Error::FileNotFound)?;
        self.raise_level_of(file, document, to)
    }

    /// [`raise_compatibility_level`](Self::raise_compatibility_level) of a backup read by its index:
    /// `file` is its [`StreamedIndex::database_entry`], `document` its bytes.
    pub fn raise_level_of(&mut self, file: &FileEntry, document: &[u8], to: u32) -> Result<(), Error> {
        if compatibility_level(document).is_none_or(|l| l >= to) {
            return Ok(());
        }
        let mut doc = decode_xml(document, PART)?;
        let at = level(&xml::parse(&doc, PART)?).and_then(|e| e.content.clone());
        let Some(at) = at else {
            return Ok(());
        };
        doc.replace_range(at, &to.to_string());
        self.replace(&file.path, encode(&doc, detect_encoding(document)))
    }
}
