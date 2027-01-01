//! The compatibility level and the language of the database a backup holds, in its database object document
//! (`<id>.<version>.db.xml`, elements `CompatibilityLevel` and `Language` of `Database`;
//! `docs/formats/datamodel-fresh.md`): `metadata.sqlitedb` does not hold them.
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
    of_database(e, "CompatibilityLevel")
}

fn of_database<'e>(e: &'e Element, name: &str) -> Option<&'e Element> {
    e.child("ObjectDefinition")?.child("Database")?.child(name)
}

/// The compatibility level a database document says.
pub fn compatibility_level(document: &[u8]) -> Option<u32> {
    let doc = decode_xml(document, PART).ok()?;
    level(&xml::parse(&doc, PART).ok()?)?.text.trim().parse().ok()
}

/// The language (LCID) a database document says.
pub fn language(document: &[u8]) -> Option<u32> {
    let doc = decode_xml(document, PART).ok()?;
    let doc = xml::parse(&doc, PART).ok()?;
    of_database(&doc, "Language")?.text.trim().parse().ok()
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
        self.change_database(file, document, Some(to), None)
    }

    /// [`raise_level_of`](Self::raise_level_of) to `level`, and the database's language made `language` (an
    /// LCID), here and in the list of the BackupLog. What the document does not say stays unsaid.
    pub fn change_database(
        &mut self,
        file: &FileEntry,
        document: &[u8],
        level_to: Option<u32>,
        language_to: Option<u32>,
    ) -> Result<(), Error> {
        let level_to = level_to.filter(|to| compatibility_level(document).is_some_and(|l| l < *to));
        let from = language(document);
        let language_to = language_to.filter(|to| from.is_some_and(|l| l != *to));
        if level_to.is_none() && language_to.is_none() {
            return Ok(());
        }
        let mut doc = decode_xml(document, PART)?;
        let read = xml::parse(&doc, PART)?;
        let of = |e: Option<&Element>, to: Option<u32>| Some((e?.content.clone()?, to?));
        let mut places: Vec<_> = of(level(&read), level_to)
            .into_iter()
            .chain(of(of_database(&read, "Language"), language_to))
            .collect();
        // (the last one first: a place before it does not move)
        places.sort_by_key(|(at, _)| std::cmp::Reverse(at.start));
        for (at, to) in places {
            doc.replace_range(at, &to.to_string());
        }
        if let (Some(from), Some(to)) = (from, language_to) {
            self.list_language(from, to);
        }
        self.replace(&file.path, encode(&doc, detect_encoding(document)))
    }
}
