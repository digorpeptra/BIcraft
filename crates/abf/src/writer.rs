//! The writer: re-packs a parsed backup with files replaced, removed or added
//! (see `docs/formats/abf.md`, "Writer").
//!
//! The three XML documents (header `BackupLog`, files-section `BackupLog`, `VirtualDirectory`)
//! are not re-serialized from a model: the writer patches the text of the few numeric
//! elements that change (sizes, offsets, counts), cuts out the entries of removed files, inserts
//! entries for added ones, and leaves every other byte as it was. An
//! unchanged document is copied verbatim, so writing a canonical Power BI backup without
//! changes reproduces it byte for byte.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{PoisonError, RwLock, RwLockReadGuard};

use bicraft_env::aside::FileBytes;

use crate::abf::{Abf, METADATA_NAME};
use crate::header::HEADER_XML_OFFSET;
use crate::text::{TextEncoding, decode_xml, detect_encoding, encode, utf16_len_before_nul};
use crate::xml::{self, Element};
use crate::{
    Error, FileEntry, FileKind, PAGE_SIZE, StreamedIndex, streamed_header, streamed_index, streamed_log_range,
};

/// A number stored as the text of an element, with the byte range of that text.
#[derive(Debug, Clone)]
struct NumField {
    span: Range<usize>,
    value: u64,
}

/// Replacement text for a byte range of a document.
type Patch = (Range<usize>, String);

/// An XML document of the original stream, kept for patching.
#[derive(Debug, Clone)]
struct XmlDoc<'a> {
    original: &'a [u8],
    text: String,
    encoding: TextEncoding,
    /// Re-encoding the decoded text gives back `original`: patching changes nothing else.
    faithful: bool,
}

impl<'a> XmlDoc<'a> {
    fn new(original: &'a [u8], part: &'static str) -> Result<(XmlDoc<'a>, Element), Error> {
        let text = decode_xml(original, part)?;
        let encoding = detect_encoding(original);
        let faithful = encode(&text, encoding) == original;
        let root = xml::parse(&text, part)?;
        Ok((
            XmlDoc {
                original,
                text,
                encoding,
                faithful,
            },
            root,
        ))
    }

    /// The document with `patches` applied: the original bytes when there are none.
    fn render(&self, mut patches: Vec<Patch>, part: &'static str) -> Result<Cow<'a, [u8]>, Error> {
        if patches.is_empty() {
            return Ok(Cow::Borrowed(self.original));
        }
        if !self.faithful {
            return Err(Error::Unsupported(format!(
                "the {part} does not re-encode byte for byte, so it cannot be patched"
            )));
        }
        // Insertions (empty ranges) go before a replacement starting at the same place.
        patches.sort_by_key(|(r, _)| (r.start, r.end));
        let bad = || Error::Write(format!("overlapping or out-of-range patches in the {part}"));
        let mut out = String::with_capacity(self.text.len().saturating_add(32 * patches.len()));
        let mut pos = 0usize;
        for (range, value) in &patches {
            if range.start < pos {
                return Err(bad());
            }
            out.push_str(self.text.get(pos..range.start).ok_or_else(bad)?);
            out.push_str(value);
            pos = range.end;
        }
        out.push_str(self.text.get(pos..).ok_or_else(bad)?);
        Ok(Cow::Owned(encode(&out, self.encoding)))
    }
}

/// Reads a numeric child element and the range of its text. `None` when absent.
fn num_child(e: &Element, name: &str, part: &'static str) -> Result<Option<NumField>, Error> {
    let Some(child) = e.child(name) else {
        return Ok(None);
    };
    let bad = |reason: &str| Error::Malformed {
        part,
        reason: format!("{name} {reason}"),
    };
    let span = child.content.clone().ok_or_else(|| bad("has no text"))?;
    let value = child.text.trim().parse().map_err(|_| bad("is not a number"))?;
    Ok(Some(NumField { span, value }))
}

fn required_num(e: &Element, name: &str, part: &'static str) -> Result<NumField, Error> {
    num_child(e, name, part)?.ok_or_else(|| Error::Malformed {
        part,
        reason: format!("no {name}"),
    })
}

/// Queues a patch when the stored value differs from `value`.
fn set(patches: &mut Vec<Patch>, field: &NumField, value: u64) {
    if field.value != value {
        patches.push((field.span.clone(), value.to_string()));
    }
}

/// The numeric fields of the header `BackupLog` that depend on the layout.
#[derive(Debug, Clone)]
struct HeaderFields {
    directory_offset: NumField,
    directory_size: NumField,
    file_count: Option<NumField>,
    data_offset: Option<NumField>,
}

/// The virtual-directory entry of an original file.
#[derive(Debug, Clone)]
struct DirEntry {
    size: NumField,
    offset: NumField,
    /// The whole `<BackupFile>` element.
    span: Range<usize>,
    /// Everything after `m_cbOffsetHeader` inside the element (`Delete`, timestamps), when the
    /// element starts with `Path`, `Size`, `m_cbOffsetHeader`. Copied into added entries.
    tail: Option<Range<usize>>,
}

/// One `BackupFile` record of the files-section BackupLog naming an original file.
#[derive(Debug, Clone)]
struct LogRecord {
    size: Option<NumField>,
    /// The whole `<BackupFile>` element.
    span: Range<usize>,
    /// Index into [`AbfWriter::groups`].
    group: usize,
}

/// A `FileGroup` of the files-section BackupLog.
#[derive(Debug, Clone)]
struct LogGroup {
    /// `PersistLocationPath`, unescaped: the absolute folder of the database files.
    persist_root: Option<String>,
    /// Where the content of its (last) `FileList` ends: records appended to the group go here.
    list_end: Option<usize>,
    /// The largest `LastWriteTime` of its records.
    max_write_time: Option<u64>,
}

/// The bytes of a file.
#[derive(Debug, Clone)]
enum Data<'a> {
    /// Where the original backup has them (with any CRC end marker).
    Original(Range<usize>),
    New(Cow<'a, [u8]>),
    /// In memory or set aside.
    Kept(FileBytes),
}

impl Data<'_> {
    fn len(&self) -> usize {
        match self {
            Data::Original(r) => r.len(),
            Data::New(b) => b.len(),
            Data::Kept(b) => b.len(),
        }
    }
}

#[derive(Debug, Clone)]
struct WriterFile<'a> {
    path: String,
    storage_path: String,
    kind: FileKind,
    data: Data<'a>,
    removed: bool,
    dir: DirEntry,
    /// Every BackupLog record that names this file.
    log: Vec<LogRecord>,
}

/// A file added by [`AbfWriter::add`].
#[derive(Debug, Clone)]
struct AddedFile<'a> {
    path: String,
    storage_path: String,
    data: Data<'a>,
}

/// The documents of a backup a writer needs: the files' bytes stay where they are.
#[derive(Debug, Clone, Copy)]
pub struct Documents<'a> {
    /// The first [`PAGE_SIZE`] bytes.
    pub page: &'a [u8],
    /// The virtual directory ([`crate::Header::directory_offset`]).
    pub directory: &'a [u8],
    /// The BackupLog ([`crate::streamed_log_range`]).
    pub log: &'a [u8],
}

/// Re-packs a parsed [`Abf`], with files replaced, removed or added.
///
/// ```no_run
/// # fn demo(decompressed: &[u8], new_sqlite: Vec<u8>) -> Result<Vec<u8>, bicraft_abf::Error> {
/// let abf = bicraft_abf::Abf::parse(decompressed)?;
/// let mut writer = abf.to_writer()?;
/// writer.replace_metadata_sqlitedb(new_sqlite)?;
/// writer.remove("Sales (12).tbl/13.prt/1.Sales (12).Old (14).0.idf")?;
/// writer.add("Sales (12).tbl/13.prt/1.Sales (12).New (40).0.idf", vec![0u8; 16])?;
/// writer.finish()
/// # }
/// ```
///
/// Adding or removing a file only changes the container (directory entry, BackupLog record,
/// layout). The `StorageFolder`/`StorageFile` rows of `metadata.sqlitedb` that name the file are
/// the caller's job (`bicraft-metadata` produces them together with the file list).
#[derive(Debug, Clone)]
pub struct AbfWriter<'a> {
    /// The backup it was made from; `None` when only its documents were read.
    original: Option<&'a [u8]>,
    /// The original header page (BOM, signature, XML, padding), possibly short.
    header_page: &'a [u8],
    header: XmlDoc<'a>,
    header_fields: HeaderFields,
    directory: XmlDoc<'a>,
    log: XmlDoc<'a>,
    log_index: usize,
    crc_markers: bool,
    files: Vec<WriterFile<'a>>,
    groups: Vec<LogGroup>,
    /// The languages the BackupLog lists, and those to write in their place.
    languages: Vec<NumField>,
    relanguaged: Vec<Patch>,
    added: Vec<AddedFile<'a>>,
    names: Names,
}

/// The files kept, by name in ASCII lower case, so that a file is found or added without reading
/// the others' names (a data model has a dozen files a column).
#[derive(Debug, Clone, Default)]
struct Names {
    /// By logical path: the original files, then the added ones, in order.
    paths: HashMap<String, Vec<Target>>,
    /// By virtual-directory name, likewise.
    storage: HashMap<String, Vec<Target>>,
    /// Every virtual-directory name an added file cannot take, the removed files' included.
    used: HashSet<String>,
}

impl Names {
    fn of(files: &[WriterFile<'_>], added: &[AddedFile<'_>]) -> Self {
        let mut names = Names::default();
        names.used.insert(LOG_STORAGE_NAME.to_ascii_lowercase());
        for (i, f) in files.iter().enumerate() {
            if f.removed {
                names.used.insert(f.storage_path.to_ascii_lowercase());
            } else {
                names.add(&f.path, &f.storage_path, Target::Original(i));
            }
        }
        for (i, a) in added.iter().enumerate() {
            names.add(&a.path, &a.storage_path, Target::Added(i));
        }
        names
    }

    fn add(&mut self, path: &str, storage: &str, target: Target) {
        let storage = storage.to_ascii_lowercase();
        self.used.insert(storage.clone());
        self.storage.entry(storage).or_default().push(target);
        self.paths
            .entry(path.to_ascii_lowercase())
            .or_default()
            .push(target);
    }

    /// The file is no longer kept; its virtual-directory name stays taken.
    fn remove(&mut self, path: &str, storage: &str, target: Target) {
        for (map, name) in [(&mut self.paths, path), (&mut self.storage, storage)] {
            if let Some(list) = map.get_mut(&name.to_ascii_lowercase()) {
                list.retain(|t| *t != target);
            }
        }
    }

    fn has_path(&self, path: &str) -> bool {
        self.paths
            .get(&path.to_ascii_lowercase())
            .is_some_and(|t| !t.is_empty())
    }
}

impl<'a> Abf<'a> {
    /// A writer holding every file of this backup, ready to [`AbfWriter::replace`],
    /// [`AbfWriter::remove`] or [`AbfWriter::add`] files and [`AbfWriter::finish`].
    pub fn to_writer(&self) -> Result<AbfWriter<'a>, Error> {
        AbfWriter::new(self)
    }
}

impl<'a> AbfWriter<'a> {
    /// Same as [`Abf::to_writer`].
    pub fn new(abf: &Abf<'a>) -> Result<AbfWriter<'a>, Error> {
        let bytes = abf.bytes;
        let h = &abf.list.header;
        let directory = usize::try_from(h.directory_offset)
            .ok()
            .zip(usize::try_from(h.directory_size).ok())
            .and_then(|(o, n)| bytes.get(o..o.checked_add(n)?))
            .ok_or_else(|| malformed("virtual directory", "out of bounds"))?;
        let log = abf.list.files.iter().find(|f| f.kind == FileKind::BackupLog);
        let documents = Documents {
            page: bytes.get(..bytes.len().min(PAGE_SIZE)).unwrap_or_default(),
            directory,
            log: log.and_then(|f| abf.stored(f)).unwrap_or_default(),
        };
        let mut writer = AbfWriter::of_documents(&documents, &abf.list.files, h.crc_markers, bytes.len())?;
        writer.original = Some(bytes);
        Ok(writer)
    }

    /// The writer of a backup of `len` bytes whose files are not read: `index` is that of its
    /// `documents` ([`crate::streamed_index`]). Its output is [`into_backup`](Self::into_backup).
    pub fn of_index(
        index: &StreamedIndex,
        documents: &Documents<'a>,
        len: usize,
    ) -> Result<AbfWriter<'a>, Error> {
        AbfWriter::of_documents(documents, &index.files, index.header.crc_markers, len)
    }

    fn of_documents(
        documents: &Documents<'a>,
        entries: &[FileEntry],
        crc_markers: bool,
        len: usize,
    ) -> Result<AbfWriter<'a>, Error> {
        let header_page = documents.page;
        let xml_area = header_page.get(HEADER_XML_OFFSET..).unwrap_or_default();
        let header_xml = xml_area.get(..utf16_len_before_nul(xml_area)).unwrap_or_default();
        let (header, root) = XmlDoc::new(header_xml, "header")?;
        let header_fields = HeaderFields {
            directory_offset: required_num(&root, "m_cbOffsetHeader", "header")?,
            directory_size: required_num(&root, "DataSize", "header")?,
            file_count: num_child(&root, "Files", "header")?,
            data_offset: num_child(&root, "m_cbOffsetData", "header")?,
        };

        let (directory, dir_root) = XmlDoc::new(documents.directory, "virtual directory")?;
        let dir_entries: Vec<&Element> = dir_root.children_named("BackupFile").collect();
        if dir_entries.len() != entries.len() {
            return Err(malformed(
                "virtual directory",
                "entry count differs from the parse",
            ));
        }

        let log_index = entries
            .iter()
            .position(|f| f.kind == FileKind::BackupLog)
            .ok_or_else(|| malformed("virtual directory", "no BackupLog"))?;

        let mut files = Vec::with_capacity(entries.len());
        for (f, d) in entries.iter().zip(&dir_entries) {
            const PART: &str = "virtual directory";
            if d.child_text("Path") != Some(f.storage_path.as_str()) {
                return Err(malformed(PART, "entry order differs from the parse"));
            }
            let end = f
                .offset
                .checked_add(f.stored_size)
                .filter(|end| *end <= len)
                .ok_or_else(|| malformed(PART, "file data out of bounds"))?;
            files.push(WriterFile {
                path: f.path.clone(),
                storage_path: f.storage_path.clone(),
                kind: f.kind,
                data: Data::Original(f.offset..end),
                removed: false,
                dir: DirEntry {
                    size: required_num(d, "Size", PART)?,
                    offset: required_num(d, "m_cbOffsetHeader", PART)?,
                    span: d.span.clone(),
                    tail: dir_tail(d),
                },
                log: Vec::new(),
            });
        }

        let (log, log_root) = XmlDoc::new(documents.log, "BackupLog")?;
        let mut languages = Vec::new();
        for list in log_root.children_named("Languages") {
            for l in list.children_named("Language") {
                if let (Ok(value), Some(span)) = (l.text.trim().parse(), l.content.clone()) {
                    languages.push(NumField { span, value });
                }
            }
        }
        let by_storage: HashMap<String, usize> = files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.storage_path.to_ascii_uppercase(), i))
            .collect();
        let mut groups = Vec::new();
        for list_of_groups in log_root.children_named("FileGroups") {
            for group in list_of_groups.children_named("FileGroup") {
                let gi = groups.len();
                let mut info = LogGroup {
                    persist_root: group.child_text("PersistLocationPath").map(str::to_string),
                    list_end: None,
                    max_write_time: None,
                };
                for list in group.children_named("FileList") {
                    info.list_end = list.content.as_ref().map(|c| c.end);
                    for rec in list.children_named("BackupFile") {
                        if let Ok(Some(t)) = num_child(rec, "LastWriteTime", "BackupLog") {
                            info.max_write_time =
                                Some(info.max_write_time.map_or(t.value, |m| m.max(t.value)));
                        }
                        let Some(storage) = rec.child_text("StoragePath") else {
                            continue;
                        };
                        if let Some(file) = by_storage
                            .get(&storage.to_ascii_uppercase())
                            .and_then(|&i| files.get_mut(i))
                        {
                            file.log.push(LogRecord {
                                size: num_child(rec, "Size", "BackupLog")?,
                                span: rec.span.clone(),
                                group: gi,
                            });
                        }
                    }
                }
                groups.push(info);
            }
        }

        Ok(AbfWriter {
            original: None,
            header_page,
            header,
            header_fields,
            directory,
            log,
            log_index,
            crc_markers,
            names: Names::of(&files, &[]),
            files,
            groups,
            languages,
            relanguaged: Vec::new(),
            added: Vec::new(),
        })
    }

    /// Lists the language `to` in the BackupLog in place of `from`.
    pub(crate) fn list_language(&mut self, from: u32, to: u32) {
        for l in self.languages.iter().filter(|l| l.value == u64::from(from)) {
            self.relanguaged.push((l.span.clone(), to.to_string()));
        }
    }

    /// Number of files the output will hold (virtual directory entries, the BackupLog
    /// included): the original ones minus the removed ones plus the added ones.
    pub fn len(&self) -> usize {
        self.files
            .iter()
            .filter(|f| !f.removed)
            .count()
            .saturating_add(self.added.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Replaces the content of one file. `path` is resolved like [`Abf::entry`] (logical
    /// path, exact then ASCII case-insensitive with `\` as `/`, then storage name), except
    /// that a path matching several files is an error instead of picking the first. A file
    /// added by [`add`](Self::add) can be replaced by its path too.
    ///
    /// The BackupLog cannot be replaced (the writer generates it), and nothing can be
    /// replaced in a backup with CRC end markers (the marker format is unknown).
    /// Timestamps (`LastWriteTime`, `CreatedTimestamp`, `Access`) keep their original
    /// values, so the output depends only on the input and the replacements.
    pub fn replace(&mut self, path: &str, data: impl Into<Cow<'a, [u8]>>) -> Result<(), Error> {
        let data = data.into();
        match self.resolve(path)? {
            Target::Original(index) => self.replace_at(index, data),
            Target::Added(index) => {
                let added = self.added.get_mut(index).ok_or(Error::FileNotFound)?;
                added.data = Data::New(data);
                Ok(())
            }
        }
    }

    /// Replaces `metadata.sqlitedb` (found by file name, case-insensitive).
    pub fn replace_metadata_sqlitedb(&mut self, data: impl Into<Cow<'a, [u8]>>) -> Result<(), Error> {
        let index = unique(
            self.files
                .iter()
                .enumerate()
                .filter(|(_, f)| !f.removed && file_name(&f.path).eq_ignore_ascii_case(METADATA_NAME))
                .map(|(i, _)| i),
        )
        .unwrap_or(Err(Error::FileNotFound))?;
        self.replace_at(index, data.into())
    }

    /// Removes one file: its data, its virtual-directory entry and every BackupLog record
    /// naming it. `path` is resolved as in [`replace`](Self::replace); removing a file added
    /// by [`add`](Self::add) cancels the addition.
    ///
    /// The BackupLog cannot be removed, nor anything in a backup with CRC end markers.
    pub fn remove(&mut self, path: &str) -> Result<(), Error> {
        self.check_editable("removing files")?;
        match self.resolve(path)? {
            Target::Original(index) => {
                let file = self.files.get_mut(index).ok_or(Error::FileNotFound)?;
                if file.kind == FileKind::BackupLog {
                    return Err(Error::Unsupported(
                        "removing the BackupLog: the writer generates it".into(),
                    ));
                }
                file.removed = true;
                self.names
                    .remove(&file.path, &file.storage_path, Target::Original(index));
            }
            Target::Added(index) => {
                if index < self.added.len() {
                    self.added.remove(index);
                    self.names = Names::of(&self.files, &self.added);
                }
            }
        }
        Ok(())
    }

    /// Adds a file at logical `path` (relative to the database folder, `/` or `\` separated,
    /// e.g. `Sales (12).tbl/13.prt/1.Sales (12).Amount (14).0.idf`).
    ///
    /// The file gets a fresh storage name (20 upper-case hex digits shaped like the start of a
    /// version-4 GUID, as Power BI's are; derived from the path, so the output is
    /// deterministic), a virtual-directory entry and a BackupLog record in the file group that
    /// holds `metadata.sqlitedb` (else the last group), with the absolute path built from the
    /// group's `PersistLocationPath`. New files are stored just before `metadata.sqlitedb`
    /// (else just before the BackupLog), in the order they were added. Timestamps are copied:
    /// the directory ones from that neighbor's entry, the log `LastWriteTime` is the group's
    /// latest.
    ///
    /// Errors: [`Error::PathExists`] when a file (not removed) already has the path (ASCII
    /// case-insensitive); [`Error::Unsupported`] for an empty, absolute or `..` path, for a
    /// backup with CRC end markers or without a BackupLog file group.
    pub fn add(&mut self, path: &str, data: impl Into<Cow<'a, [u8]>>) -> Result<(), Error> {
        self.add_data(path, Data::New(data.into()))
    }

    /// [`add`](Self::add) of bytes that may be set aside, read when the backup is
    /// ([`into_backup`](Self::into_backup)).
    pub fn add_kept(&mut self, path: &str, data: FileBytes) -> Result<(), Error> {
        self.add_data(path, Data::Kept(data))
    }

    fn add_data(&mut self, path: &str, data: Data<'a>) -> Result<(), Error> {
        self.check_editable("adding files")?;
        let path = normalize_new_path(path)?;
        if self.names.has_path(&path) {
            return Err(Error::PathExists);
        }
        if self.groups.is_empty() {
            return Err(Error::Unsupported(
                "adding a file to a backup whose BackupLog has no file group".into(),
            ));
        }
        let storage_path = self.fresh_storage_name(&path);
        self.names
            .add(&path, &storage_path, Target::Added(self.added.len()));
        self.added.push(AddedFile {
            path,
            storage_path,
            data,
        });
        Ok(())
    }

    fn check_editable(&self, what: &str) -> Result<(), Error> {
        if self.crc_markers {
            return Err(Error::Unsupported(format!(
                "{what} in a backup with CRC end markers"
            )));
        }
        Ok(())
    }

    fn fresh_storage_name(&self, path: &str) -> String {
        let mut salt = 0u64;
        loop {
            let name = storage_name(path, salt);
            if !self.names.used.contains(&name.to_ascii_lowercase()) {
                return name;
            }
            salt = salt.wrapping_add(1);
        }
    }

    fn replace_at(&mut self, index: usize, data: Cow<'a, [u8]>) -> Result<(), Error> {
        self.check_editable("replacing files")?;
        let file = self.files.get_mut(index).ok_or(Error::FileNotFound)?;
        if file.kind == FileKind::BackupLog {
            return Err(Error::Unsupported(
                "replacing the BackupLog: the writer generates it".into(),
            ));
        }
        file.data = Data::New(data);
        Ok(())
    }

    fn resolve(&self, path: &str) -> Result<Target, Error> {
        let wanted = path.replace('\\', "/");
        let path_of = |t: &Target| match *t {
            Target::Original(i) => self.files.get(i).map(|f| f.path.as_str()),
            Target::Added(i) => self.added.get(i).map(|a| a.path.as_str()),
        };
        let pick = |found: Vec<Target>| -> Option<Result<Target, Error>> {
            let first = *found.first()?;
            Some(if found.len() == 1 {
                Ok(first)
            } else {
                Err(Error::AmbiguousPath(found.len()))
            })
        };
        let named = |map: &HashMap<String, Vec<Target>>, name: &str| {
            map.get(&name.to_ascii_lowercase()).cloned().unwrap_or_default()
        };
        let paths = named(&self.names.paths, &wanted);
        let exact = paths
            .iter()
            .copied()
            .filter(|t| path_of(t) == Some(wanted.as_str()))
            .collect();
        pick(exact)
            .or_else(|| pick(paths))
            .or_else(|| pick(named(&self.names.storage, path)))
            .unwrap_or(Err(Error::FileNotFound))
    }

    /// Where added files go: before the last `metadata.sqlitedb` that is kept, else before the
    /// BackupLog. Returns the index in `files`.
    fn anchor(&self) -> usize {
        self.files
            .iter()
            .enumerate()
            .rev()
            .find(|(_, f)| !f.removed && f.kind == FileKind::MetadataSqlite)
            .map_or(self.log_index, |(i, _)| i)
    }

    /// Writes the backup: header page, files back to back from offset 4096 (the original ones
    /// in their order, minus the removed ones, with the added ones before the anchor), zero
    /// padding to the next page, the virtual directory, zero padding to the next page. Every
    /// size, offset and count is updated; the output is parsed back before it is returned.
    pub fn finish(&self) -> Result<Vec<u8>, Error> {
        let original = self
            .original
            .ok_or_else(|| Error::Write("the files of the backup were not read".into()))?;
        // (the files' bytes are borrowed by the copy, not copied, unless the writer owns them)
        let layout = self.clone().assemble()?;
        let mut out = Vec::with_capacity(layout.total);
        for p in layout.pieces {
            match p {
                Data::Original(r) => out.extend_from_slice(original.get(r).ok_or_else(lost)?),
                Data::New(b) => out.extend_from_slice(&b),
                Data::Kept(b) => out.extend_from_slice(&b.read().map_err(unread)?),
            }
        }
        layout.check.of(&out)?;
        Ok(out)
    }

    /// The backup to write over the original one ([`Backup::over`]): it borrows nothing, and holds
    /// only what the original does not.
    pub fn into_backup(self) -> Result<Backup, Error> {
        let layout = self.assemble()?;
        let pieces = layout
            .pieces
            .into_iter()
            .map(|p| match p {
                Data::Original(r) => Kept::Original(r),
                Data::New(b) => Kept::New(NewBytes::of(b.into_owned())),
                Data::Kept(b) => Kept::New(NewBytes::of(b)),
            })
            .collect();
        Ok(Backup {
            pieces,
            total: layout.total,
            check: layout.check,
        })
    }

    fn assemble(mut self) -> Result<Layout<'a>, Error> {
        let anchor = self.anchor();
        let anchor_file = self
            .files
            .get(anchor)
            .ok_or_else(|| Error::Write("no anchor for added files".into()))?;

        // 1. The BackupLog: sizes of replaced files, records of removed and added files.
        let mut log_patches = std::mem::take(&mut self.relanguaged);
        for f in &self.files {
            for rec in &f.log {
                if f.removed {
                    log_patches.push((rec.span.clone(), String::new()));
                } else if matches!(f.data, Data::New(_))
                    && let Some(size) = &rec.size
                {
                    set(&mut log_patches, size, f.data.len() as u64);
                }
            }
        }
        if !self.added.is_empty() {
            let (group, at) = self.log_insertion(anchor_file)?;
            let root = group.persist_root.as_deref().unwrap_or_default();
            let mut records = String::new();
            for a in &self.added {
                records.push_str("<BackupFile><Path>");
                records.push_str(&escape(&absolute_path(root, &a.path)));
                records.push_str("</Path><StoragePath>");
                records.push_str(&a.storage_path);
                records.push_str("</StoragePath>");
                if let Some(t) = group.max_write_time {
                    records.push_str(&format!("<LastWriteTime>{t}</LastWriteTime>"));
                }
                records.push_str(&format!("<Size>{}</Size></BackupFile>", a.data.len()));
            }
            log_patches.push((at..at, records));
        }
        let log = self.log.render(log_patches, "BackupLog")?;

        // 2. Layout of the files section, in output order.
        let order = self.output_order(anchor);
        let sizes: Vec<u64> = order
            .iter()
            .map(|item| match item {
                Item::Original(i) if *i == self.log_index => log.len() as u64,
                Item::Original(i) => self.files.get(*i).map_or(0, |f| f.data.len() as u64),
                Item::Added(i) => self.added.get(*i).map_or(0, |a| a.data.len() as u64),
            })
            .collect();
        let (offsets, files_end) = file_offsets(&sizes)?;

        // 3. The virtual directory.
        let mut dir_patches = Vec::new();
        let mut inserted = String::new();
        let tail = anchor_file
            .dir
            .tail
            .clone()
            .and_then(|r| self.directory.text.get(r))
            .unwrap_or("<Delete>false</Delete>");
        for ((item, &offset), &size) in order.iter().zip(&offsets).zip(&sizes) {
            match item {
                Item::Original(i) => {
                    if let Some(f) = self.files.get(*i) {
                        set(&mut dir_patches, &f.dir.size, size);
                        set(&mut dir_patches, &f.dir.offset, offset);
                    }
                }
                Item::Added(i) => {
                    if let Some(a) = self.added.get(*i) {
                        inserted.push_str(&format!(
                            "<BackupFile><Path>{}</Path><Size>{size}</Size>\
                             <m_cbOffsetHeader>{offset}</m_cbOffsetHeader>{tail}</BackupFile>",
                            a.storage_path
                        ));
                    }
                }
            }
        }
        for f in self.files.iter().filter(|f| f.removed) {
            dir_patches.push((f.dir.span.clone(), String::new()));
        }
        if !inserted.is_empty() {
            let at = anchor_file.dir.span.start;
            dir_patches.push((at..at, inserted));
        }
        let directory = self.directory.render(dir_patches, "virtual directory")?;
        let dir_offset = align_page(files_end)?;
        let end = dir_offset
            .checked_add(directory.len() as u64)
            .and_then(|e| align_page(e).ok())
            .ok_or_else(too_large)?;

        // 4. The header.
        let hf = &self.header_fields;
        let mut header_patches = Vec::new();
        set(&mut header_patches, &hf.directory_offset, dir_offset);
        set(&mut header_patches, &hf.directory_size, directory.len() as u64);
        if let Some(n) = &hf.file_count {
            set(&mut header_patches, n, order.len() as u64);
        }
        if let Some(n) = &hf.data_offset {
            set(&mut header_patches, n, PAGE_SIZE as u64);
        }
        let header_unchanged = header_patches.is_empty();
        let header_xml = self.header.render(header_patches, "header")?;

        // 5. Assemble.
        let total = usize::try_from(end).map_err(|_| too_large())?;
        let mut head = Vec::with_capacity(PAGE_SIZE);
        if header_unchanged {
            head.extend_from_slice(self.header_page);
        } else {
            head.extend_from_slice(self.header_page.get(..HEADER_XML_OFFSET).unwrap_or_default());
            head.extend_from_slice(&header_xml);
        }
        if head.len() > PAGE_SIZE {
            return Err(Error::Write(
                "the header XML does not fit in the header page".into(),
            ));
        }
        head.resize(PAGE_SIZE, 0);
        let check = Check {
            files: order.len(),
            added: self
                .added
                .iter()
                .map(|a| (a.storage_path.clone(), a.path.clone(), a.data.len()))
                .collect(),
        };
        let mut pieces = Vec::with_capacity(order.len().saturating_add(4));
        pieces.push(Data::New(Cow::Owned(head)));
        let mut log = Some(log);
        for item in &order {
            let data = match item {
                Item::Original(i) if *i == self.log_index => log.take().map(Data::New),
                Item::Original(i) => self
                    .files
                    .get_mut(*i)
                    .map(|f| std::mem::replace(&mut f.data, Data::Original(0..0))),
                Item::Added(i) => self
                    .added
                    .get_mut(*i)
                    .map(|a| std::mem::replace(&mut a.data, Data::Original(0..0))),
            };
            pieces.extend(data);
        }
        // (under a page each)
        let pad = |from: u64, to: u64| -> Result<Data<'a>, Error> {
            let n = usize::try_from(to.saturating_sub(from)).map_err(|_| too_large())?;
            Ok(Data::New(Cow::Owned(vec![0; n])))
        };
        let dir_end = dir_offset.saturating_add(directory.len() as u64);
        pieces.push(pad(files_end, dir_offset)?);
        pieces.push(Data::New(directory));
        pieces.push(pad(dir_end, end)?);
        Ok(Layout { pieces, total, check })
    }

    /// The file group and text position where BackupLog records of added files go: before the
    /// anchor's record (`metadata.sqlitedb`), else at the end of the last group's file list.
    fn log_insertion(&self, anchor: &WriterFile<'a>) -> Result<(&LogGroup, usize), Error> {
        if anchor.kind != FileKind::BackupLog
            && let Some(rec) = anchor.log.first()
            && let Some(group) = self.groups.get(rec.group)
        {
            return Ok((group, rec.span.start));
        }
        self.groups
            .iter()
            .rev()
            .find_map(|g| g.list_end.map(|end| (g, end)))
            .ok_or_else(|| {
                Error::Unsupported("adding a file to a backup whose BackupLog has no file list".into())
            })
    }

    /// The files of the output, in stream order.
    fn output_order(&self, anchor: usize) -> Vec<Item> {
        let mut order = Vec::with_capacity(self.len());
        for (i, f) in self.files.iter().enumerate() {
            if i == anchor {
                order.extend((0..self.added.len()).map(Item::Added));
            }
            if !f.removed {
                order.push(Item::Original(i));
            }
        }
        order
    }
}

/// The output, in order.
struct Layout<'a> {
    pieces: Vec<Data<'a>>,
    total: usize,
    check: Check,
}

/// What the output must parse back as.
struct Check {
    files: usize,
    /// Each added file's storage name, path and size.
    added: Vec<(String, String, usize)>,
}

impl Check {
    fn of(&self, out: &[u8]) -> Result<(), Error> {
        self.files(Abf::parse(out).map_err(unparsed)?.files())
    }

    fn files(&self, back: &[FileEntry]) -> Result<(), Error> {
        if back.len() != self.files {
            return Err(Error::Write("the output lost files".into()));
        }
        let mut written = HashMap::with_capacity(back.len());
        for f in back {
            written.entry(f.storage_path.as_str()).or_insert(f);
        }
        let reads_back = |(storage, path, size): &(String, String, usize)| {
            let found = written.get(storage.as_str());
            found.is_some_and(|f| f.path == *path && f.size == *size)
        };
        if !self.added.iter().all(reads_back) {
            return Err(Error::Write(
                "an added file does not read back at its path".into(),
            ));
        }
        Ok(())
    }
}

/// A backup to write over the one it was made from ([`AbfWriter::into_backup`]).
pub struct Backup {
    pieces: Vec<Kept>,
    total: usize,
    check: Check,
}

enum Kept {
    /// Bytes of the original backup.
    Original(Range<usize>),
    New(NewBytes),
}

/// Bytes the original backup has not, until they are asked for no more ([`Backup::written_before`]).
struct NewBytes {
    len: usize,
    held: RwLock<FileBytes>,
}

impl NewBytes {
    fn of(bytes: impl Into<FileBytes>) -> Self {
        let bytes = bytes.into();
        NewBytes {
            len: bytes.len(),
            held: RwLock::new(bytes),
        }
    }

    fn held(&self) -> RwLockReadGuard<'_, FileBytes> {
        self.held.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn into_bytes(self) -> FileBytes {
        self.held.into_inner().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Kept {
    fn len(&self) -> usize {
        match self {
            Kept::Original(r) => r.len(),
            Kept::New(b) => b.len,
        }
    }
}

/// The part of the output that may move for it to be written in place.
const MOVED_SHARE: usize = 8;

/// Reads a range of the backup a new one is made from.
pub type ReadOriginal<'r> = &'r dyn Fn(Range<usize>) -> Result<Vec<u8>, Error>;

/// Whether the original backup holds `bytes` at `at`: read a piece at a time, up to the first that
/// differs, a short one first (most files of a table given new rows differ from their start).
fn holds(original: ReadOriginal<'_>, at: usize, bytes: &FileBytes) -> Result<bool, Error> {
    const FIRST: usize = 64 << 10;
    const PIECE: usize = 8 << 20;
    let mut from = 0usize;
    while from < bytes.len() {
        let size = if from == 0 { FIRST } else { PIECE };
        let to = from.saturating_add(size).min(bytes.len());
        let piece = bytes.read_range(from..to).map_err(unread)?;
        if original(at.saturating_add(from)..at.saturating_add(to))? != *piece {
            return Ok(false);
        }
        from = to;
    }
    Ok(true)
}

impl Backup {
    /// Its size in bytes.
    pub fn len(&self) -> usize {
        self.total
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// Each piece, with where it starts.
    fn places(&self) -> impl Iterator<Item = (usize, &Kept)> {
        self.pieces.iter().scan(0usize, |at, p| {
            let from = *at;
            *at = at.saturating_add(p.len());
            Some((from, p))
        })
    }

    /// The ranges, in order, that hold the bytes the original backup, of `len` bytes, has at the same
    /// place: the files that stay there, and the documents that `original` shows did not change.
    pub fn unchanged(&self, len: usize, original: ReadOriginal<'_>) -> Result<Vec<Range<usize>>, Error> {
        let mut same: Vec<Range<usize>> = Vec::new();
        for (at, p) in self.places() {
            let here = at..at.saturating_add(p.len());
            let kept = match p {
                Kept::Original(r) => r.start == at,
                Kept::New(b) => here.end <= len && holds(original, at, &b.held())?,
            };
            if !kept || here.is_empty() {
                continue;
            }
            match same.last_mut() {
                Some(last) if last.end == at => last.end = here.end,
                _ => same.push(here),
            }
        }
        Ok(same)
    }

    /// The files that stay, but at another place: where each starts now, and the bytes of the original backup it is.
    /// Those that follow one another in both are one.
    pub fn moved(&self) -> Vec<(usize, Range<usize>)> {
        let mut moved: Vec<(usize, Range<usize>)> = Vec::new();
        for (at, p) in self.places() {
            let Kept::Original(r) = p else { continue };
            if r.start == at || r.is_empty() {
                continue;
            }
            match moved.last_mut() {
                Some((from, last)) if last.end == r.start && from.saturating_add(last.len()) == at => {
                    last.end = r.end;
                }
                _ => moved.push((at, r.clone())),
            }
        }
        moved
    }

    /// The bytes `range` of the new backup, those of the kept files read from `original`.
    pub fn read(&self, range: Range<usize>, original: ReadOriginal<'_>) -> Result<Vec<u8>, Error> {
        if range.end > self.total {
            return Err(Error::Write("a range outside the new backup".into()));
        }
        let mut out = Vec::new();
        for (at, p) in self.places() {
            // (room for all once some of it is copied)
            if !out.is_empty() {
                out.reserve(range.len().saturating_sub(out.len()));
            }
            let from = range.start.max(at).saturating_sub(at);
            let to = range.end.min(at.saturating_add(p.len())).saturating_sub(at);
            if from >= to {
                continue;
            }
            match p {
                Kept::Original(r) => {
                    let start = r.start.saturating_add(from);
                    out.extend_from_slice(&original(start..start.saturating_add(to - from))?);
                }
                Kept::New(b) => {
                    let held = b.held();
                    match held.read_range(from..to).map_err(unread)? {
                        // (read from a file, and all there is to give)
                        Cow::Owned(bytes) if bytes.len() == range.len() => out = bytes,
                        bytes => out.extend_from_slice(&bytes),
                    }
                }
            }
        }
        if out.len() != range.len() {
            return Err(lost());
        }
        Ok(out)
    }

    /// The bytes before `at` are written and will not be read again ([`Backup::read`]): the new files
    /// that end there are let go of.
    pub fn written_before(&self, at: usize) {
        for (from, p) in self.places() {
            if from.saturating_add(p.len()) > at {
                break;
            }
            if let Kept::New(b) = p {
                let mut held = b.held.write().unwrap_or_else(PoisonError::into_inner);
                *held = Vec::new().into();
            }
        }
    }

    /// Reads the documents of the new backup back, as [`Backup::over`] does with the whole: its files.
    pub fn check(&self, original: ReadOriginal<'_>) -> Result<Vec<FileEntry>, Error> {
        let get = |offset: u64, size: u64| {
            let from = usize::try_from(offset).map_err(|_| too_large())?;
            let size = usize::try_from(size).map_err(|_| too_large())?;
            self.read(from..from.saturating_add(size), original)
        };
        let header = streamed_header(&get(0, PAGE_SIZE as u64)?).map_err(unparsed)?;
        let directory = get(header.directory_offset, header.directory_size)?;
        let (at, size) = streamed_log_range(&header, &directory).map_err(unparsed)?;
        let index = streamed_index(header, &directory, &get(at, size)?).map_err(unparsed)?;
        self.check.files(&index.files)?;
        Ok(index.files)
    }

    /// The new backup, made from `original`, the bytes the writer was made from: in place when
    /// nearly all of them stay where they are (a change of the metadata, files added at the end),
    /// so that the two are not held at once. The bytes are [`AbfWriter::finish`]'s.
    pub fn over(self, mut original: Vec<u8>) -> Result<Vec<u8>, Error> {
        let mut at = 0usize;
        let mut places = Vec::with_capacity(self.pieces.len());
        let mut moved = 0usize;
        for p in self.pieces {
            if matches!(&p, Kept::Original(r) if r.start != at) {
                moved = moved.saturating_add(p.len());
            }
            let len = p.len();
            places.push((at, p));
            at = at.saturating_add(len);
        }
        if at != self.total {
            return Err(Error::Write("the output has another size than its layout".into()));
        }
        let out = if moved > self.total / MOVED_SHARE {
            let mut out = Vec::with_capacity(self.total);
            for (_, p) in places {
                match p {
                    Kept::Original(r) => out.extend_from_slice(original.get(r).ok_or_else(lost)?),
                    Kept::New(b) => out.extend_from_slice(&b.into_bytes().read().map_err(unread)?),
                }
            }
            out
        } else {
            // the few that move are taken out before anything is written over them
            for (at, p) in &mut places {
                if let Kept::Original(r) = p
                    && r.start != *at
                {
                    *p = Kept::New(NewBytes::of(original.get(r.clone()).ok_or_else(lost)?.to_vec()));
                }
            }
            original.reserve_exact(self.total.saturating_sub(original.len()));
            original.resize(self.total, 0);
            for (at, p) in places {
                let to = original
                    .get_mut(at..at.saturating_add(p.len()))
                    .ok_or_else(lost)?;
                match p {
                    Kept::Original(_) => {}
                    Kept::New(b) => to.copy_from_slice(&b.into_bytes().read().map_err(unread)?),
                }
            }
            original
        };
        self.check.of(&out)?;
        Ok(out)
    }
}

/// A file resolved by path: an original one (index into `files`) or an added one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Original(usize),
    Added(usize),
}

/// A file of the output, in stream order.
#[derive(Debug, Clone, Copy)]
enum Item {
    Original(usize),
    Added(usize),
}

/// Virtual-directory name of the BackupLog; never handed out to an added file.
const LOG_STORAGE_NAME: &str = "LOG";

/// The range after `m_cbOffsetHeader` inside a directory `BackupFile` element, when the
/// element starts with `Path`, `Size`, `m_cbOffsetHeader` (the Power BI shape).
fn dir_tail(e: &Element) -> Option<Range<usize>> {
    let names: Vec<&str> = e.children.iter().take(3).map(|c| c.name.as_str()).collect();
    if names != ["Path", "Size", "m_cbOffsetHeader"] {
        return None;
    }
    let start = e.children.get(2)?.span.end;
    let end = e.content.as_ref()?.end;
    (start <= end).then_some(start..end)
}

/// Checks and normalizes the logical path of a file to add: `/` separators, relative, no
/// empty, `.` or `..` segment, no control character.
fn normalize_new_path(path: &str) -> Result<String, Error> {
    let p = path.replace('\\', "/");
    let bad = |why: &str| {
        Err(Error::Unsupported(format!(
            "cannot add a file at this path: {why}"
        )))
    };
    if p.is_empty() {
        return bad("empty path");
    }
    if p.chars().any(char::is_control) {
        return bad("control character");
    }
    if p.contains(':') {
        return bad("drive or stream separator");
    }
    if p.split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return bad("absolute path or empty, `.` or `..` segment");
    }
    if p.eq_ignore_ascii_case(LOG_STORAGE_NAME) {
        return bad("reserved name");
    }
    Ok(p)
}

/// `root\rel` with `\` separators (the absolute server path of a BackupLog record).
fn absolute_path(root: &str, rel: &str) -> String {
    let rel = rel.replace('/', "\\");
    if root.is_empty() {
        rel
    } else if root.ends_with('\\') {
        format!("{root}{rel}")
    } else {
        format!("{root}\\{rel}")
    }
}

/// Escapes text for an XML element.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A storage name for an added file: 20 upper-case hex digits, digit 13 = `4` and digit 17 in
/// `8`–`B`, like the first 80 bits of a version-4 GUID (the shape of every Power BI storage
/// name observed). Deterministic in `path` and `salt`.
pub(crate) fn storage_name(path: &str, salt: u64) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ salt.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for b in path.to_ascii_uppercase().bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    let a = splitmix(h);
    let b = splitmix(a);
    let variant = ['8', '9', 'A', 'B'];
    let mut digits: Vec<char> = format!("{a:016X}{:04X}", b & 0xffff).chars().collect();
    if let Some(d) = digits.get_mut(12) {
        *d = '4';
    }
    if let (Some(d), Some(&v)) = (digits.get_mut(16), variant.get(((b >> 16) & 3) as usize)) {
        *d = v;
    }
    digits.into_iter().collect()
}

fn splitmix(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// `Some(Ok(i))` for exactly one index, `Some(Err)` for several, `None` for none.
fn unique(mut indices: impl Iterator<Item = usize>) -> Option<Result<usize, Error>> {
    let first = indices.next()?;
    let more = indices.count();
    Some(if more == 0 {
        Ok(first)
    } else {
        Err(Error::AmbiguousPath(more.saturating_add(1)))
    })
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn malformed(part: &'static str, reason: &str) -> Error {
    Error::Malformed {
        part,
        reason: reason.to_string(),
    }
}

/// Bytes set aside that cannot be read back.
fn unread(e: std::io::Error) -> Error {
    Error::Write(format!("the new files cannot be read back: {e}"))
}

fn lost() -> Error {
    Error::Write("a file is outside the original backup".into())
}

fn unparsed(e: Error) -> Error {
    Error::Write(format!("the output does not parse: {e}"))
}

fn too_large() -> Error {
    Error::Write("the backup would exceed the addressable size".into())
}

/// Offsets of files stored back to back from the end of the header page, and the end of
/// the last one. Checked: hostile sizes return an error.
pub(crate) fn file_offsets(sizes: &[u64]) -> Result<(Vec<u64>, u64), Error> {
    let mut offsets = Vec::with_capacity(sizes.len());
    let mut pos = PAGE_SIZE as u64;
    for &size in sizes {
        offsets.push(pos);
        pos = pos.checked_add(size).ok_or_else(too_large)?;
    }
    Ok((offsets, pos))
}

/// Rounds up to a multiple of the page size.
pub(crate) fn align_page(n: u64) -> Result<u64, Error> {
    let page = PAGE_SIZE as u64;
    n.checked_next_multiple_of(page).ok_or_else(too_large)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn patches_only_the_given_ranges() {
        let bytes = utf16("<a><n> 7 </n><m>x</m></a>");
        let (doc, root) = XmlDoc::new(&bytes, "t").unwrap();
        assert!(doc.faithful);
        let n = required_num(&root, "n", "t").unwrap();
        assert_eq!(n.value, 7);
        let mut patches = Vec::new();
        set(&mut patches, &n, 7);
        assert!(patches.is_empty(), "an unchanged value is not rewritten");
        assert!(matches!(doc.render(patches, "t").unwrap(), Cow::Borrowed(_)));
        let mut patches = Vec::new();
        set(&mut patches, &n, 1234);
        assert_eq!(
            doc.render(patches, "t").unwrap().into_owned(),
            utf16("<a><n>1234</n><m>x</m></a>")
        );
        assert!(required_num(&root, "m", "t").is_err());
        assert!(required_num(&root, "z", "t").is_err());
        let selfclosing = utf16("<a><n/></a>");
        let (_, root) = XmlDoc::new(&selfclosing, "t").unwrap();
        assert!(num_child(&root, "n", "t").is_err());
    }

    #[test]
    fn unfaithful_documents_are_copied_but_not_patched() {
        // An unpaired surrogate decodes lossily, so re-encoding would change it.
        let mut bytes = utf16("<a><n>1</n><x>");
        bytes.extend_from_slice(&[0x00, 0xD8]);
        bytes.extend(utf16("</x></a>"));
        let (doc, root) = XmlDoc::new(&bytes, "t").unwrap();
        assert!(!doc.faithful);
        assert_eq!(doc.render(Vec::new(), "t").unwrap(), &bytes[..]);
        let n = required_num(&root, "n", "t").unwrap();
        let mut patches = Vec::new();
        set(&mut patches, &n, 2);
        assert!(matches!(doc.render(patches, "t"), Err(Error::Unsupported(_))));
    }

    #[test]
    fn overlapping_patches_are_rejected() {
        let (doc, _) = XmlDoc::new(b"<a>12345</a>", "t").unwrap();
        let patches = vec![(3..6, "x".to_string()), (4..7, "y".to_string())];
        assert!(matches!(doc.render(patches, "t"), Err(Error::Write(_))));
        let out_of_range = vec![(3..99, "x".to_string())];
        assert!(doc.render(out_of_range, "t").is_err());
    }
}
