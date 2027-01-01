//! Writes that do not hold the stored backup. It is read by ranges
//! ([`bicraft_xpress9::RangedDataModel`]): its documents and `metadata.sqlitedb`, and the files of the
//! columns a structural write asks for ([`crate::structural::DataModelEditor::open_stored`]). The new
//! part is compressed a chunk at a time, and the compressed blocks of what stays where it is are copied
//! from the stored part: all but a few for a measure, a format or a description
//! (`docs/formats/pbix-package.md`, "Writes that do not hold the backup").
//!
//! Role: write pbix (incremental)

use std::ops::Range;
use std::sync::OnceLock;

use bicraft_abf::{AbfWriter, Documents, FileEntry, PAGE_SIZE, StreamedIndex};
use bicraft_env::aside::{FileBytes, Growing};
use bicraft_metadata as md;
use bicraft_model::SemanticModel;
use bicraft_xpress9::{DataModelInfo, NewBackup, PartSink, PartSource, RangedDataModel, StoredBytes};

use crate::structural::{Changes, diff};
use crate::{DataModelLimits, Error, metadata_error};

/// A stored `DataModel` whose metadata alone was read.
pub struct StoredModel<'s> {
    source: &'s dyn PartSource,
    ranged: RangedDataModel<'s>,
    /// The whole backup, once a range of it could not be read ([`StoredModel::range`]).
    whole: OnceLock<Option<Vec<u8>>>,
    info: DataModelInfo,
    index: StreamedIndex,
    page: Vec<u8>,
    directory: Vec<u8>,
    log: Vec<u8>,
    /// The database document, when there is one.
    document: Option<Vec<u8>>,
    sqlitedb: Vec<u8>,
    base: SemanticModel,
}

/// The folder a backup's log says it was made in when BIcraft writes it (docs/formats/datamodel-fresh.md).
const OWN_FOLDER: &str = r"\\?\C:\bicraft\Data";
/// How the folder that takes the place of another starts.
pub const NO_FOLDER: &str = r"C:\redacted\x";

/// The backup `abf` with the folders of the machine that made it, which its log says before the name of
/// each file, replaced by others of the same length; whether there was one.
fn without_folders(abf: &mut [u8]) -> Result<bool, Error> {
    let (log, folders) = {
        let read = bicraft_abf::Abf::parse(abf)?;
        let log = read
            .files()
            .iter()
            .find(|f| f.kind == bicraft_abf::FileKind::BackupLog);
        let Some(log) = log.filter(|f| f.size == f.stored_size) else {
            return Ok(false);
        };
        let range = log.offset..log.offset.saturating_add(log.size);
        let Some(Ok((text, _))) = abf
            .get(range.clone())
            .map(|b| bicraft_opc::decode_text("BackupLog", b))
        else {
            return Ok(false);
        };
        let mut folders = Vec::new();
        for (open, close) in [
            ("<ServerRoot>", "</ServerRoot>"),
            ("<PersistLocationPath>", "</PersistLocationPath>"),
            ("<StorageLocationPath>", "</StorageLocationPath>"),
        ] {
            for piece in text.split(open).skip(1) {
                let Some((path, _)) = piece.split_once(close) else {
                    continue;
                };
                // (the database's own folder is in the one that says whose machine it is)
                let folder = match path.rsplit_once('\\') {
                    Some((folder, _)) if open != "<ServerRoot>" => folder,
                    _ => path,
                };
                let known = folder.starts_with(OWN_FOLDER) || folder.starts_with(NO_FOLDER);
                if folder.len() > 3 && !known && !folders.iter().any(|f| f == folder) {
                    folders.push(folder.to_string());
                }
            }
        }
        (range, folders)
    };
    let Some(bytes) = abf.get_mut(log).filter(|_| !folders.is_empty()) else {
        return Ok(false);
    };
    // the longest first: one may be in another
    let mut folders = folders;
    folders.sort_by_key(|f| std::cmp::Reverse(f.len()));
    let wide = bytes.starts_with(&[0xff, 0xfe]) || bytes.get(1) == Some(&0);
    for f in &folders {
        let old: Vec<u8> = if wide {
            f.encode_utf16().flat_map(u16::to_le_bytes).collect()
        } else {
            f.as_bytes().to_vec()
        };
        let units = if wide { old.len() / 2 } else { old.len() };
        let filler = NO_FOLDER.bytes().chain(std::iter::repeat(b'x')).take(units);
        let new: Vec<u8> = if wide {
            filler.flat_map(|b| [b, 0]).collect()
        } else {
            filler.collect()
        };
        let mut at = 0usize;
        while let Some(end) = at.checked_add(old.len()).filter(|e| *e <= bytes.len()) {
            match bytes.get_mut(at..end) {
                Some(here) if *here == *old => {
                    here.copy_from_slice(&new);
                    at = end;
                }
                _ => at = at.saturating_add(1),
            }
        }
    }
    Ok(true)
}

/// The `DataModel` part `part` with what its metadata database keeps of deleted and moved rows
/// zeroed ([`bicraft_sqlite::wipe_free_space`]), and without the folders of the machine that made it
/// ([`without_folders`]); `None`: it keeps nothing.
pub fn without_deleted_rows(part: &[u8], limits: &DataModelLimits) -> Result<Option<Vec<u8>>, Error> {
    let info = bicraft_xpress9::inspect_datamodel(part)?;
    let mut abf = crate::decompress_data_model(part, limits)?;
    let folders = without_folders(&mut abf)?;
    let edits = {
        let read = bicraft_abf::Abf::parse(&abf)?;
        let old = read.metadata_sqlitedb().ok_or(Error::NoMetadata)?;
        let (sqlitedb, wiped) = bicraft_sqlite::wipe_free_space(old)
            .map_err(|e| Error::Abf(bicraft_abf::Error::Write(format!("metadata.sqlitedb: {e}"))))?;
        if wiped == 0 {
            return if folders {
                crate::structural::seal(&info, abf).map(Some)
            } else {
                Ok(None)
            };
        }
        Edits {
            sqlitedb,
            ..Edits::default()
        }
    };
    // the blocks of what stays are copied when the part is read by ranges
    let source = &part;
    if !folders
        && let Ok(m) = StoredModel::open(source, limits)
        && let Ok(new) = m.rewritten(
            Edits {
                sqlitedb: edits.sqlitedb.clone(),
                ..Edits::default()
            },
            None,
        )
    {
        return new.map(held).transpose();
    }
    let new = crate::structural::backup(&abf, edits)?.over(abf)?;
    crate::structural::seal(&info, new).map(Some)
}

/// The stored rows of `abf` (segments, their statistics, dictionaries and hash indexes) that its metadata name
/// nowhere, as those a deleted table leaves: nothing reads them.
fn unlisted(abf: &bicraft_abf::Abf<'_>) -> Result<Vec<String>, Error> {
    use bicraft_abf::FileKind as F;
    let unread = |e: &dyn std::fmt::Display| Error::Structural(format!("metadata.sqlitedb: {e}"));
    let db = abf.metadata_sqlitedb().ok_or(Error::NoMetadata)?;
    let db = bicraft_sqlite::Database::from_bytes(db).map_err(|e| unread(&e))?;
    let mut listed = std::collections::HashSet::new();
    for t in db.tables() {
        for row in db.rows(&t.name).map_err(|e| unread(&e))? {
            for v in row.map_err(|e| unread(&e))?.values {
                if let bicraft_sqlite::Value::Text(s) = v
                    && let Some(name) = s.rsplit(['\\', '/']).next()
                {
                    listed.insert(name.to_lowercase());
                }
            }
        }
    }
    Ok(abf
        .files()
        .iter()
        .filter(|f| matches!(f.kind, F::Idf | F::IdfMeta | F::Dictionary | F::HashIndex))
        .filter(|f| {
            let name = f.name().to_lowercase();
            // (a segment and its statistics go together)
            let of = name.strip_suffix("meta").unwrap_or(&name);
            !listed.contains(&name) && !listed.contains(of)
        })
        .map(|f| f.path.clone())
        .collect())
}

/// The `DataModel` part `part` without the stored rows that no table of its metadata has ([`unlisted`]); `None`: it
/// has none.
pub fn without_unlisted_files(part: &[u8], limits: &DataModelLimits) -> Result<Option<Vec<u8>>, Error> {
    let info = bicraft_xpress9::inspect_datamodel(part)?;
    let abf = crate::decompress_data_model(part, limits)?;
    let new = {
        let read = bicraft_abf::Abf::parse(&abf)?;
        let all = unlisted(&read)?;
        if all.is_empty() {
            return Ok(None);
        }
        let mut w = read.to_writer()?;
        for path in &all {
            w.remove(path)?;
        }
        w.finish()?
    };
    crate::structural::seal(&info, new).map(Some)
}

/// The new part, as it is compressed.
struct Sink(Growing);

impl PartSink for Sink {
    fn put(&mut self, bytes: &[u8]) -> Result<(), bicraft_xpress9::Error> {
        let put = self.0.put(bytes);
        put.map_err(|e| bicraft_xpress9::Error::Read(format!("a temporary file: {e}")))
    }
}

/// A new part set aside that cannot be read back.
pub(crate) fn unread(e: std::io::Error) -> Error {
    Error::Structural(format!("the new DataModel cannot be read back: {e}"))
}

/// The bytes of a new part, in memory.
fn held(part: FileBytes) -> Result<Vec<u8>, Error> {
    part.into_vec().map_err(unread)
}

/// What a write changes in a backup.
#[derive(Default)]
pub(crate) struct Edits {
    /// `metadata.sqlitedb`.
    pub sqlitedb: Vec<u8>,
    pub removes: Vec<String>,
    pub adds: Vec<md::FileToWrite>,
    /// The compatibility level the database is raised to.
    pub level: Option<u32>,
    /// The language (LCID) the database takes.
    pub language: Option<u32>,
}

impl Edits {
    pub fn into_backup(
        self,
        mut writer: AbfWriter<'_>,
        old: &[u8],
        document: Option<(&FileEntry, &[u8])>,
    ) -> Result<bicraft_abf::Backup, Error> {
        for r in &self.removes {
            writer.remove(r)?;
        }
        for a in self.adds {
            writer.add_kept(&a.path, a.bytes)?;
        }
        if self.sqlitedb.as_slice() != old {
            writer.replace_metadata_sqlitedb(self.sqlitedb)?;
        }
        if let Some((file, document)) = document {
            writer.change_database(file, document, self.level, self.language)?;
        }
        Ok(writer.into_backup()?)
    }
}

fn read(ranged: &RangedDataModel<'_>, r: Range<usize>) -> Result<Vec<u8>, bicraft_abf::Error> {
    ranged
        .read(r)
        .map_err(|e| bicraft_abf::Error::Write(format!("the stored backup: {e}")))
}

/// The bytes at `offset`, as the documents of a backup give places.
fn at(ranged: &RangedDataModel<'_>, offset: u64, size: u64) -> Result<Vec<u8>, bicraft_abf::Error> {
    let outside = || bicraft_abf::Error::Write("a document outside the stored backup".into());
    let from = usize::try_from(offset).map_err(|_| outside())?;
    let size = usize::try_from(size).map_err(|_| outside())?;
    read(ranged, from..from.checked_add(size).ok_or_else(outside)?)
}

impl<'s> StoredModel<'s> {
    /// Reads the model of the part `source`. An error also for a part that is to be read whole (not
    /// compressed, over `limits`, or not one the fast decoder reads).
    pub fn open(source: &'s dyn PartSource, limits: &DataModelLimits) -> Result<Self, Error> {
        let info = bicraft_xpress9::inspect_source(source)?;
        let ranged = RangedDataModel::new(source)?;
        let (len, limit) = (ranged.len(), limits.limit_for(source.size()));
        if len > limit {
            return Err(Error::DataModelTooLarge {
                part: source.size(),
                declared: len as u64,
                limit,
            });
        }
        ranged.read_ahead(ranged.decode_ahead(&[0..1, len.saturating_sub(1)..len]));
        let (index, sqlitedb) = crate::backup_index_at(&mut |offset, size| Ok(at(&ranged, offset, size)?))?;
        let base = crate::model_from_sqlitedb(&sqlitedb, index.compatibility_level)?;
        let header = &index.header;
        let page = read(&ranged, 0..PAGE_SIZE.min(len))?;
        let directory = at(&ranged, header.directory_offset, header.directory_size)?;
        let (log_at, log_size) = bicraft_abf::streamed_log_range(header, &directory)?;
        let log = at(&ranged, log_at, log_size)?;
        let document = index
            .database_entry()
            .map(|f| at(&ranged, f.offset as u64, f.size as u64))
            .transpose()?;
        Ok(StoredModel {
            source,
            ranged,
            whole: OnceLock::new(),
            info,
            index,
            page,
            directory,
            log,
            document,
            sqlitedb,
            base,
        })
    }

    pub(crate) fn sqlitedb(&self) -> &[u8] {
        &self.sqlitedb
    }

    /// Bytes of the decompressed backup.
    pub(crate) fn backup_len(&self) -> usize {
        self.ranged.len()
    }

    /// Every file of the backup.
    pub(crate) fn files(&self) -> &[FileEntry] {
        &self.index.files
    }

    /// The bytes of the file at `path`; `None`: it is not there, or cannot be read.
    pub(crate) fn file(&self, path: &str) -> Option<Vec<u8>> {
        let f = self.index.entry(path).filter(|f| !f.compressed)?;
        self.range(f.offset..f.offset.checked_add(f.size)?).ok()
    }

    /// The size of the file at `path`.
    pub(crate) fn size(&self, path: &str) -> Option<usize> {
        self.index.entry(path).map(|f| f.size)
    }

    /// The bytes `r` of the backup. Blocks the fast decoder does not vouch for are left to the
    /// reference one, which decompresses the whole.
    fn range(&self, r: Range<usize>) -> Result<Vec<u8>, bicraft_abf::Error> {
        read(&self.ranged, r.clone()).or_else(|e| {
            let whole = self.whole.get_or_init(|| self.ranged.whole().ok());
            let bytes = whole.as_deref().and_then(|b| b.get(r));
            bytes.map(<[u8]>::to_vec).ok_or(e)
        })
    }

    /// The part as it is stored.
    pub(crate) fn part(&self) -> Result<Vec<u8>, Error> {
        let mut part = vec![0; self.source.size()];
        self.source.reader()?.read(0, &mut part)?;
        Ok(part)
    }

    /// The stored model.
    pub fn base(&self) -> &SemanticModel {
        &self.base
    }

    /// Structural differences of `model` from the stored one: none for [`write`](Self::write).
    pub fn changes(&self, model: &SemanticModel) -> Changes {
        diff(&self.base, model)
    }

    /// [`write`](Self::write); `None`: the part is to be written whole, which gives the new one or says
    /// what is wrong with the stored one.
    pub fn write_or_whole(&self, model: &SemanticModel) -> Option<Result<Option<Vec<u8>>, Error>> {
        match self.write(model, None) {
            Err(Error::Xpress9(e)) if e != bicraft_xpress9::Error::OutOfTime => None,
            Err(Error::Abf(_)) => None,
            done => Some(done),
        }
    }

    /// The `DataModel` part of `model`, which holds the stored rows; `None` when nothing changed.
    /// `now`: an explicit clock (Windows FILETIME ticks).
    pub fn write(&self, model: &SemanticModel, now: Option<i64>) -> Result<Option<Vec<u8>>, Error> {
        let sqlitedb = match now {
            Some(t) => md::write_sqlitedb_at(&self.sqlitedb, model, t),
            None => md::write_sqlitedb(&self.sqlitedb, model),
        }
        .map_err(metadata_error)?;
        let edits = Edits {
            sqlitedb,
            level: model.compatibility_level,
            ..Edits::default()
        };
        self.rewritten(edits, None)?.map(held).transpose()
    }

    /// The part with `edits` in its backup, in memory or put in `part` as it is compressed; `None` when they
    /// change nothing.
    pub(crate) fn rewritten(&self, edits: Edits, part: Option<Growing>) -> Result<Option<FileBytes>, Error> {
        let stored = |r: Range<usize>| self.range(r);
        let documents = Documents {
            page: &self.page,
            directory: &self.directory,
            log: &self.log,
        };
        let writer = AbfWriter::of_index(&self.index, &documents, self.ranged.len())?;
        let document = self.index.database_entry().zip(self.document.as_deref());
        let new = edits.into_backup(writer, &self.sqlitedb, document)?;
        let files = new.check(&stored)?;
        let same = new.unchanged(self.ranged.len(), &stored)?;
        if new.len() == self.ranged.len() && same.first() == Some(&(0..new.len())) {
            return Ok(None);
        }
        let bytes = |r: Range<usize>| {
            new.read(r, &stored)
                .map_err(|e| bicraft_xpress9::Error::Read(e.to_string()))
        };
        let mut part = Sink(part.unwrap_or_else(Growing::in_memory));
        bicraft_xpress9::recompress_datamodel_to(
            self.source,
            &self.info,
            NewBackup::Once {
                len: new.len(),
                read: &bytes,
                // the new files go as they are written
                done: &|at| new.written_before(at),
            },
            &StoredBytes {
                same: &same,
                moved: &new.moved(),
            },
            crate::cuts::of(&files, |r| bytes(r).ok()),
            &bicraft_env::deadline::here(),
            &mut part,
        )?;
        part.0.finish().map(Some).map_err(unread)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structural::{DataModelEditor, StructuralData};

    const NOW: i64 = 134_364_379_681_883_581;

    /// A save by ranges writes, byte for byte, the part the save of the whole backup writes, in as
    /// many saves one after the other; a part that says nothing new is not written.
    #[test]
    fn a_save_by_ranges_is_the_whole_one() {
        let limits = DataModelLimits::default();
        let mut part = crate::large::tests::random_part();
        let mut model = crate::read_data_model(&part).unwrap();
        let first = part.clone();
        let stored = &first.as_slice();
        let open = StoredModel::open(stored, &limits).unwrap();
        assert_eq!(open.base(), &model);
        assert!(open.changes(&model).is_empty());
        assert!(open.write(&model, Some(NOW)).unwrap().is_none(), "nothing new");
        type Edit = fn(&mut SemanticModel);
        let edits: [Edit; 4] = [
            |m| {
                m.tables[0].measures.push(bicraft_model::Measure {
                    name: "Sum of a".into(),
                    expression: "SUM ( T[a] )".into(),
                    lineage_tag: Some("0b8f3a3e-1111-4222-8333-444455556666".into()),
                    ..bicraft_model::Measure::default()
                });
            },
            // more than the file had, then much less
            |m| m.tables[0].measures[0].description = Some("long ".repeat(200_000)),
            |m| m.tables[0].measures.clear(),
            |m| m.compatibility_level = Some(1702),
        ];
        for (i, edit) in edits.iter().enumerate() {
            edit(&mut model);
            let old = std::mem::take(&mut part);
            let source = &old.as_slice();
            let ranged = StoredModel::open(source, &limits).unwrap();
            let ranged = ranged.write(&model, Some(NOW)).unwrap().unwrap();
            for editor in [
                DataModelEditor::open(&old, &limits),
                DataModelEditor::open_stored(source, &limits),
            ] {
                let data = StructuralData::default();
                let editor = editor.unwrap().into_refreshed(&model, data, &[], &[], Some(NOW));
                assert!(ranged == editor.unwrap().into_vec().unwrap(), "edit {i}");
            }
            part = ranged;
            let back = crate::read_data_model(&part).unwrap();
            assert_eq!(back.tables[0].measures, model.tables[0].measures, "edit {i}");
        }
    }

    /// Bytes of the stored part that do not decode are found, or left to the whole reader, not written
    /// over.
    #[test]
    fn a_damaged_part_is_not_saved_by_ranges() {
        let limits = DataModelLimits::default();
        let mut part = crate::large::tests::random_part();
        let mut model = crate::read_data_model(&part).unwrap();
        model.description = Some("edited".into());
        let end = part.len();
        part[end - 3000..].fill(0xA5);
        assert!(StoredModel::open(&part.as_slice(), &limits).is_err());
        assert!(crate::write_data_model(&part, &model).is_err());
        assert!(crate::write_data_model(&part[..end / 2], &model).is_err());
    }
}
