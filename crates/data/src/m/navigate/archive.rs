//! The Navigator of a ZIP archive: the files its directory lists, each with the items the Navigator
//! gives for a file of its kind, and the M that takes a file out of the archive. Power Query has no
//! function that opens an archive, so the query reads the archive's directory itself with
//! `Binary.Range` and unpacks one file with `Binary.Decompress` (docs/formats/archives.md).
//!
//! Role: navigate zip

use std::collections::HashSet;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::PathBuf;

use bicraft_env::scratch::Scratch;

use super::super::fastcsv::MOST_SWOLLEN;
use super::super::flow_error;
use super::super::lib::misc::decode;
use super::super::value::Bin;
use super::*;

/// The bytes the end of an archive's directory is looked for in: its record and the longest comment.
const TAIL: u64 = 22 + 65_535;
/// The largest directory read: that of about a million files.
const MAX_DIRECTORY: u64 = 64 << 20;
/// The archive's files unpacked to be listed, as a multiple of the largest file read whole.
const UNPACKED: usize = 4;
/// Most archives of a folder opened to list their files, and to be appended.
const MAX_ARCHIVES: usize = 20;
const MAX_APPENDED: usize = 1_000;
/// The step of an item's query that is the file taken out of the archive.
const EXTRACTED: &str = "#\"Extracted File\"";
/// What a 4-byte field holds when its value is in the 8-byte fields of Zip64 (APPNOTE 4.4.1.4).
const LONG: u64 = 0xFFFF_FFFF;

/// A file of an archive, as its directory describes it.
#[derive(Debug, PartialEq)]
struct Entry {
    name: String,
    encrypted: bool,
    /// 0: stored, 8: deflated; others are not unpacked.
    method: u16,
    crc: u32,
    packed: u64,
    size: u64,
    /// Where its bytes start in the archive.
    start: u64,
}

fn wrong(why: &str) -> Error {
    Error::UnsupportedSource(format!("the archive cannot be read: {why}"))
}

fn number(bytes: &[u8], at: usize, size: usize) -> Option<u64> {
    let b = bytes.get(at..at.checked_add(size)?)?;
    b.iter()
        .rev()
        .try_fold(0u64, |n, b| n.checked_mul(256)?.checked_add(u64::from(*b)))
}

/// The `size` bytes at `at`; `None` when they are not all there.
fn part(from: &mut (impl Read + Seek), at: u64, size: u64) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    from.seek(SeekFrom::Start(at)).ok()?;
    from.take(size).read_to_end(&mut out).ok()?;
    (out.len() as u64 == size).then_some(out)
}

/// How many files an archive holds and where its directory starts and ends (APPNOTE 4.3.14 to 4.3.16).
fn ends(from: &mut (impl Read + Seek)) -> Result<(u64, u64, u64), Error> {
    let cut = || wrong("its list of files is damaged");
    let len = from.seek(SeekFrom::End(0)).map_err(|_| cut())?;
    let tail_at = len.saturating_sub(TAIL);
    let tail = part(from, tail_at, len.saturating_sub(tail_at)).ok_or_else(cut)?;
    let end = tail
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or_else(|| wrong("its list of files is missing (not a ZIP archive, or one cut short)"))?;
    let field = |at: usize, size: usize| number(&tail, end.checked_add(at)?, size);
    let (Some(disk), Some(count), Some(start)) = (field(4, 2), field(10, 2), field(16, 4)) else {
        return Err(cut());
    };
    let end = tail_at.saturating_add(end as u64);
    let several = || wrong("it is one part of an archive in several files");
    if count == 0xFFFF || start == LONG {
        let locator = end
            .checked_sub(20)
            .and_then(|at| part(from, at, 20))
            .filter(|l| l.starts_with(b"PK\x06\x07"));
        if let Some(locator) = locator {
            if number(&locator, 4, 4) != Some(0) || number(&locator, 16, 4).is_none_or(|n| n > 1) {
                return Err(several());
            }
            let cut = || wrong("its list of files is damaged (Zip64)");
            let at = number(&locator, 8, 8).ok_or_else(cut)?;
            let record = part(from, at, 56).filter(|r| r.starts_with(b"PK\x06\x06"));
            let record = record.ok_or_else(cut)?;
            let (Some(count), Some(start)) = (number(&record, 32, 8), number(&record, 48, 8)) else {
                return Err(cut());
            };
            return Ok((count, start, at));
        }
        if start == LONG {
            return Err(wrong("the end of its list of files is damaged (Zip64)"));
        }
    }
    if disk != 0 {
        return Err(several());
    }
    Ok((count, start, end))
}

/// The value of an 8-byte field of a file's Zip64 extra field (APPNOTE 4.5.3), the `nth` it holds.
fn long(extra: &[u8], nth: usize) -> Option<u64> {
    let mut at = 0usize;
    loop {
        let size = usize::try_from(number(extra, at.checked_add(2)?, 2)?).ok()?;
        let data = at.checked_add(4)?;
        if number(extra, at, 2)? == 1 {
            let held = extra.get(data..data.checked_add(size)?)?;
            return number(held, nth.checked_mul(8)?, 8);
        }
        at = data.checked_add(size)?;
    }
}

/// The files of an archive (APPNOTE 4.3.12), read as [`archive_steps`] reads them, and refused when
/// two share bytes, as those of an archive made to swell do.
fn directory(from: &mut (impl Read + Seek)) -> Result<Vec<Entry>, Error> {
    let (count, first, end) = ends(from)?;
    let cut = || match count {
        0xFFFF => wrong("its list of files is damaged, or its end (Zip64) is"),
        _ => wrong("its list of files is damaged"),
    };
    let size = end.checked_sub(first).ok_or_else(cut)?;
    if size > MAX_DIRECTORY {
        return Err(wrong(
            "its list of files is too long: extract it, then open the files in it",
        ));
    }
    let list = part(from, first, size).ok_or_else(cut)?;
    let mut at = 0usize;
    let mut out = Vec::new();
    let mut taken = Vec::new();
    for _ in 0..count {
        if list.get(at..).and_then(|b| b.get(..4)) != Some(b"PK\x01\x02") {
            return Err(cut());
        }
        let mut entry = || {
            let field = |from: usize, size: usize| number(&list, at.checked_add(from)?, size);
            let length = |from: usize| usize::try_from(field(from, 2)?).ok();
            let flags = field(8, 2)?;
            let name_at = at.checked_add(46)?;
            let extra_at = name_at.checked_add(length(28)?)?;
            let extra_end = extra_at.checked_add(length(30)?)?;
            let name = list.get(name_at..extra_at)?;
            let extra = list.get(extra_at..extra_end)?;
            let page = if flags & 0x800 == 0 { 437.0 } else { 65_001.0 };
            // the fields too large for 4 bytes, one after the other
            let mut longs = 0usize;
            let mut wide = |value: u64| match value {
                LONG => {
                    longs += 1;
                    long(extra, longs - 1)
                }
                value => Some(value),
            };
            let size = wide(field(24, 4)?)?;
            let packed = wide(field(20, 4)?)?;
            let header = wide(field(42, 4)?)?;
            let local = part(from, header, 30).filter(|l| l.starts_with(b"PK\x03\x04"))?;
            let start = header
                .checked_add(30)?
                .checked_add(number(&local, 26, 2)?)?
                .checked_add(number(&local, 28, 2)?)?;
            // (what ends the archive follows every file)
            let after = start.checked_add(packed).filter(|a| *a <= end)?;
            let entry = Entry {
                name: decode(name, Some(page)).ok()?,
                encrypted: flags & 1 != 0,
                method: u16::try_from(field(10, 2)?).ok()?,
                crc: u32::try_from(field(16, 4)?).ok()?,
                packed,
                size,
                start,
            };
            Some((entry, (header, after), extra_end.checked_add(length(32)?)?))
        };
        let (entry, place, next) = entry().ok_or_else(cut)?;
        out.push(entry);
        taken.push(place);
        at = next;
    }
    taken.sort_unstable();
    if taken.windows(2).any(|w| matches!(w, [a, b] if b.0 < a.1)) {
        return Err(wrong("files in it share the same bytes"));
    }
    Ok(out)
}

/// The start of a file of the archive ([`SNIFF_BYTES`]), which is read to its end to be checked, or why it
/// is not taken out. `left`: the bytes that may still be unpacked; past them a text file is listed on its
/// start alone, as one outside an archive is.
fn unpacked(from: &mut (impl Read + Seek), e: &Entry, left: &mut u64) -> Result<Vec<u8>, String> {
    if e.encrypted {
        return Err("the file is protected by a password: extract it, then open it".into());
    }
    let text = NavKind::from_extension(&e.name) == Some(NavKind::Csv);
    let start_only = e.size > *left;
    if start_only && !(text && e.size <= e.packed.saturating_mul(MOST_SWOLLEN)) {
        return Err(format!(
            "the archive's files take more than {left} bytes once unpacked, from this one on: extract it, then open it"
        ));
    }
    let damaged = || "the file is damaged in the archive".to_string();
    from.seek(SeekFrom::Start(e.start)).map_err(|_| damaged())?;
    let packed = from.take(e.packed);
    let mut data: Box<dyn Read> = match e.method {
        0 => Box::new(packed),
        8 => Box::new(crate::gunzip::Gunzip::bare(packed)),
        m => {
            return Err(format!(
                "the file is packed in a way Power Query does not unpack (method {m}): extract it, then open it"
            ));
        }
    };
    let mut head = Vec::new();
    data.by_ref()
        .take(SNIFF_BYTES as u64)
        .read_to_end(&mut head)
        .map_err(|_| damaged())?;
    if start_only {
        return Ok(head);
    }
    let mut crc = crc32fast::Hasher::new();
    crc.update(&head);
    let mut size = head.len() as u64;
    let mut buf = vec![0u8; 64 << 10];
    // no further than the size the directory gives
    while size <= e.size {
        let n = data.read(&mut buf).map_err(|_| damaged())?;
        if n == 0 {
            break;
        }
        size = size.saturating_add(n as u64);
        crc.update(buf.get(..n).unwrap_or_default());
    }
    *left = left.saturating_sub(size);
    if size != e.size || crc.finalize() != e.crc {
        return Err(damaged());
    }
    Ok(head)
}

/// Reads an archive's directory and unpacks its files, at most `most` bytes in all (docs/dev/checks.md, "Fuzzing",
/// `zip_read`).
pub fn exercise(bytes: &[u8], most: usize) {
    let mut from = Cursor::new(bytes);
    let mut left = most as u64;
    for e in directory(&mut from).unwrap_or_default() {
        let _ = unpacked(&mut from, &e, &mut left);
    }
}

/// The files of `Archive` as records of `Name` and `Content`, the content unpacked when it is used.
const FILES: &str = "let
        NumberAt = (at, size) => List.Accumulate(List.Reverse(Binary.ToList(Binary.Range(Archive, at, size))), 0, (sum, byte) => sum * 256 + byte),
        Length = Binary.Length(Archive),
        Tail = Binary.Range(Archive, List.Max({0, Length - 65557})),
        EndMarks = Text.PositionOf(Text.Lower(Binary.ToText(Tail, BinaryEncoding.Hex)), \"504b0506\", Occurrence.All),
        End = Length - Binary.Length(Tail) + List.Last(List.Select(EndMarks, Number.IsEven)) / 2,
        Long = 4294967295,
        IsZip64 = (NumberAt(End + 10, 2) = 65535 or NumberAt(End + 16, 4) = Long) and End >= 20 and NumberAt(End - 20, 4) = 117853008,
        LongEnd = NumberAt(End - 12, 8),
        Count = if IsZip64 then NumberAt(LongEnd + 32, 8) else NumberAt(End + 10, 2),
        First = if IsZip64 then NumberAt(LongEnd + 48, 8) else NumberAt(End + 16, 4),
        FileAt = (at) =>
            let
                NameSize = if NumberAt(at, 4) = 33639248 then NumberAt(at + 28, 2) else error \"The archive's list of files is damaged.\",
                ExtraAt = at + 46 + NameSize,
                ExtraEnd = ExtraAt + NumberAt(at + 30, 2),
                Extras = List.Generate(() => ExtraAt, each _ < ExtraEnd, each _ + 4 + NumberAt(_ + 2, 2)),
                LongAt = List.First(List.Select(Extras, each NumberAt(_, 2) = 1)) + 4,
                Sizes = {NumberAt(at + 24, 4), NumberAt(at + 20, 4), NumberAt(at + 42, 4)},
                SizeAt = (n) =>
                    if Sizes{n} = Long then NumberAt(LongAt + 8 * List.Count(List.Select(List.FirstN(Sizes, n), each _ = Long)), 8) else Sizes{n},
                Header = SizeAt(2),
                Start = Header + 30 + NumberAt(Header + 26, 2) + NumberAt(Header + 28, 2),
                Packed = Binary.Range(Archive, Start, SizeAt(1)),
                NameEncoding = if Number.BitwiseAnd(NumberAt(at + 8, 2), 2048) = 0 then 437 else 65001
            in
                [
                    Name = Text.FromBinary(Binary.Range(Archive, at + 46, NameSize), NameEncoding),
                    Content = if NumberAt(at + 10, 2) = 0 then Packed else Binary.Decompress(Packed, Compression.Deflate),
                    Next = ExtraEnd + NumberAt(at + 32, 2)
                ]
    in
        List.Generate(
            () => [Left = Count, File = FileAt(First)],
            each [Left] > 0,
            each [Left = [Left] - 1, File = FileAt([File][Next])],
            each [File]
        )";

/// The steps that read the archive `file` (an M expression) and list its files.
fn archive_steps(file: &str) -> Vec<(String, String)> {
    vec![
        ("Archive".into(), format!("Binary.Buffer({file})")),
        ("Files".into(), FILES.into()),
    ]
}

/// The steps that list the files of every archive of the folder list `source`, as they are at each refresh.
fn archives_steps(source: &str) -> Vec<(String, String)> {
    vec![
        ("Source".into(), source.into()),
        (
            "#\"Filtered Rows\"".into(),
            "Table.SelectRows(Source, each Text.Lower([Extension]) = \".zip\")".into(),
        ),
        ("FilesOf".into(), format!("(Archive) => {FILES}")),
        (
            "Files".into(),
            "List.Combine(List.Transform(#\"Filtered Rows\"[Content], each FilesOf(Binary.Buffer(_))))"
                .into(),
        ),
    ]
}

/// The starts of the `.csv` files of the archive `v`; `None` when one of them, or the archive, is not read.
fn starts_of(source: &str, v: &Value, left: &mut u64) -> Option<Vec<Vec<u8>>> {
    let Value::Binary(bin) = v else { return None };
    let mut opened = Opened::new(source, bin).ok()?;
    let files = directory(&mut opened.file).ok()?;
    let is = |e: &&Entry| e.name.to_ascii_lowercase().ends_with(".csv") && !e.name.starts_with("__MACOSX/");
    let mut out = Vec::new();
    for e in files.iter().filter(is).take(MAX_ITEMS) {
        out.push(unpacked(&mut opened.file, e, left).ok()?);
    }
    Some(out)
}

/// The steps before those of an item of the file `name`.
fn file_steps(file: &str, name: &str) -> Vec<(String, String)> {
    let mut steps = archive_steps(file);
    steps.push((
        EXTRACTED.into(),
        format!(
            "List.Single(List.Select(Files, each [Name] = {}))[Content]",
            m_literal(name)
        ),
    ));
    steps
}

/// The last part of a name, whichever way its folders are written.
fn last_part(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

/// The items of a file taken out by the expression `binary`, which starts with `head`, as the Navigator lists a file of its kind.
pub(super) fn items_of(
    binary: &str,
    file: &str,
    head: &[u8],
    (opts, nav): (&SourceOptions, &NavOptions),
) -> Result<Listed, Error> {
    let kind = match NavKind::from_extension(file) {
        Some(NavKind::Sqlite | NavKind::DuckDb) => {
            return Err(Error::UnsupportedSource(
                "a database is read from a file of its own only: extract it, then open it".into(),
            ));
        }
        Some(NavKind::Zip) => {
            return Err(Error::UnsupportedSource(
                "an archive in an archive is not read: extract it, then open it".into(),
            ));
        }
        Some(k) => k,
        None => {
            return Err(Error::UnsupportedSource(
                "a file with this extension is not read from an archive".into(),
            ));
        }
    };
    let gzip = unzipped(file).len() < file.len();
    let binary = &match gzip {
        true => format!("Binary.Decompress({binary}, Compression.GZip)"),
        false => binary.to_string(),
    };
    let head = match gzip {
        true => bytes_head(&value_of(binary, opts)?.1, SNIFF_BYTES)?,
        false => head.to_vec(),
    };
    let name = stem(file);
    let typed = NavOptions {
        no_types: true,
        ..nav.clone()
    };
    let (drafts, nav) = match kind {
        NavKind::Excel => (workbook_drafts(workbook_source(binary), opts)?, nav),
        NavKind::Csv => {
            let tab = unzipped(file).to_ascii_lowercase().ends_with(".tsv");
            (vec![csv_draft(binary, &head, name, tab, (opts, nav))], nav)
        }
        NavKind::Json => (json_or_lines(binary, name, opts)?, nav),
        NavKind::Xml => (xml_drafts(binary, &head, name, opts)?, nav),
        NavKind::Html => (html_drafts(binary, file, opts)?, nav),
        NavKind::Pdf => (pdf_drafts(pdf_call(binary, nav.pages), opts)?, nav),
        NavKind::Access => (access_drafts(access_call(binary), opts)?, &typed),
        _ => (vec![parquet_draft(binary, name)], &typed),
    };
    let mut out = Listed::default();
    for d in drafts.into_iter().take(MAX_ITEMS) {
        out.add(finish_checked(d, opts, nav));
    }
    Ok(out)
}

/// The files whose starts are `csv`, two at least, appended when they have the same headers; `steps`: those that
/// list them as `Files`.
fn appended(
    mut steps: Vec<(String, String)>,
    name: &str,
    csv: &[Vec<u8>],
    (opts, nav): (&SourceOptions, &NavOptions),
) -> Option<Draft> {
    let (first, others) = csv.split_first()?;
    if others.is_empty() {
        return None;
    }
    let read = |head: &[u8]| {
        let (code_page, text, delimiter) = sniffed(head, false, nav.culture(opts), nav);
        let start = textforms::start(&text, delimiter);
        let header = csv_header(after_lines(&text, start.skip), delimiter);
        (code_page, delimiter, start.columns, start.skip, header)
    };
    let one = read(first);
    let header = one.4.as_ref()?;
    if !others.iter().all(|head| read(head).4.as_ref() == Some(header)) {
        return None;
    }
    let mut each = format!("Csv.Document([Content], {})", csv_options(one.1, one.2, one.0));
    if one.3 > 0 {
        each = format!("Table.Skip({each}, {})", one.3);
    }
    steps.push((
        "#\"Filtered Files\"".into(),
        "List.Select(Files, each Text.EndsWith(Text.Lower([Name]), \".csv\") and not Text.StartsWith([Name], \"__MACOSX/\"))"
            .into(),
    ));
    steps.push((
        "#\"Combined Files\"".into(),
        format!(
            "Table.Combine(List.Transform(#\"Filtered Files\", each Table.PromoteHeaders({each}, [PromoteAllScalars=true])))"
        ),
    ));
    Some(Draft {
        name: format!("{name} (combined)"),
        kind: "Combined",
        steps,
        hidden: false,
        left_out: Vec::new(),
        skipped: None,
        cut: None,
    })
}

/// An archive being listed: the file it is in, kept for the time of the listing when the source gives bytes.
struct Opened {
    file: std::fs::File,
    /// The M expression that reads that file: what the items are found with.
    read: String,
    /// The folder of a file kept for the listing.
    kept: Option<Scratch>,
}

impl Opened {
    /// The archive `bin`, what the expression `source` gives.
    fn new(source: &str, bin: &Bin) -> Result<Self, Error> {
        let failed = |e: std::io::Error| wrong(&e.to_string());
        let opened = |path: PathBuf, read: String, kept: Option<Scratch>| {
            std::fs::File::open(path)
                .map(|file| Self { file, read, kept })
                .map_err(failed)
        };
        if let Some(file) = bin.unread().filter(|f| f.is_whole()) {
            // (its errors, as reading it gives them)
            file.size().map_err(flow_error)?;
            let path = file.path.clone();
            let read = match source.starts_with("File.Contents(") {
                true => source.to_string(),
                false => format!("File.Contents({})", m_literal(&path.display().to_string())),
            };
            return opened(path, read, None);
        }
        let bytes = bin.get().map_err(flow_error)?;
        let kept = Scratch::new("archive").map_err(failed)?;
        let path = kept.path().join("archive.zip");
        std::fs::write(&path, bytes.as_slice()).map_err(failed)?;
        let read = format!("File.Contents({})", m_literal(&path.display().to_string()));
        opened(path, read, Some(kept))
    }

    /// The options the items are found with: those of the source, and the file kept for them.
    fn options(&self, opts: &SourceOptions) -> SourceOptions {
        let mut opts = opts.clone();
        opts.file_roots
            .extend(self.kept.iter().map(|k| k.path().to_path_buf()));
        opts
    }
}

/// The items of the archive at `path`.
pub(super) fn list(path: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Listed, Error> {
    let source = format!("File.Contents({})", m_literal(path));
    let (_, v) = value_of(&source, opts)?;
    let mut left = budget(opts);
    list_value(&source, &v, &stem(last_part(path)), &mut left, (opts, nav))
}

/// The items of the archive `file`, the value `v` that `binary` gives, as a query that reads others the same way
/// takes them: when the archive holds one file, whatever its name is in the others.
pub(super) fn items_of_each(
    binary: &str,
    file: &str,
    v: &Value,
    (opts, nav): (&SourceOptions, &NavOptions),
) -> Result<Listed, Error> {
    let mut left = budget(opts);
    let mut listed = list_value(binary, v, &stem(last_part(file)), &mut left, (opts, nav))?;
    // the step that takes a file by its name
    let by_name = |m: &str| -> Option<String> {
        let mark = format!("{EXTRACTED} = ");
        let line = m.lines().find_map(|l| l.trim_start().strip_prefix(&mark))?;
        Some(line.trim_end_matches(',').to_string())
    };
    let named: HashSet<Option<String>> = listed.items.iter().map(|i| by_name(&i.m)).collect();
    if let (1, Some(Some(step))) = (named.len(), named.iter().next()) {
        let only = "List.Single(List.Select(Files, each not Text.EndsWith([Name], \"/\") and not \
                    Text.StartsWith([Name], \"__MACOSX/\")))[Content]";
        for i in &mut listed.items {
            i.m = i.m.replacen(step, only, 1);
        }
        for (_, b) in &mut listed.blanked {
            b.m = b.m.replacen(step, only, 1);
        }
    }
    Ok(listed)
}

/// The bytes a listing may unpack.
pub(super) fn budget(opts: &SourceOptions) -> u64 {
    opts.limits.max_bytes.saturating_mul(UNPACKED) as u64
}

/// Whether the bytes `v`, which start with `head`, are an archive of files rather than a document that is one
/// itself (an Office or an OpenDocument file, whose first file says what it is).
pub(super) fn is_archive(head: &[u8], v: &Value) -> bool {
    if !head.starts_with(b"PK\x03\x04") {
        return false;
    }
    let Value::Binary(bin) = v else { return false };
    let Ok(bytes) = bin.get() else { return false };
    directory(&mut Cursor::new(bytes.as_slice())).is_ok_and(|files| {
        !files
            .iter()
            .any(|e| matches!(e.name.as_str(), "[Content_Types].xml" | "mimetype"))
    })
}

/// An archive among the files of a folder's list.
pub(super) struct InFolder {
    pub folder: String,
    pub name: String,
    pub content: Value,
}

/// Whether the bytes `v` are a file's on this machine, read where it is.
fn in_file(v: &Value) -> bool {
    matches!(v, Value::Binary(b) if b.unread().is_some())
}

/// The items of each of a folder's archives, `rows`, its name before theirs, after their CSV files appended when
/// all have the same headers. `source`: the folder's file list, `title` its name.
pub(super) fn of_folder(
    source: &str,
    title: &str,
    rows: &[InFolder],
    (opts, nav): (&SourceOptions, &NavOptions),
) -> Listed {
    let mut out = Listed::default();
    let mut left = budget(opts);
    // (an archive that is not read, or that would be past the limits, leaves the others alone)
    if (2..=MAX_APPENDED).contains(&rows.len()) && rows.iter().all(|r| in_file(&r.content)) {
        let mut budget = left;
        let mut csv = Vec::new();
        let all = rows.iter().all(|r| {
            let found = starts_of(source, &r.content, &mut budget).filter(|f| !f.is_empty());
            found.map(|f| csv.extend(f)).is_some()
        });
        if all && let Some(d) = appended(archives_steps(source), title, &csv, (opts, nav)) {
            out.add(finish_checked(d, opts, nav));
        }
    }
    // what a service sends for the listing
    let mut received = 0usize;
    for (n, row) in rows.iter().enumerate() {
        let (folder, file, content) = (&row.folder, &row.name, &row.content);
        if out.items.len() >= MAX_ITEMS {
            break;
        }
        let name = match rows.iter().filter(|r| stem(&r.name) == stem(file)).count() {
            1 => stem(file),
            _ => format!("{folder}{file}"),
        };
        let one = format!(
            "{source}{{[#\"Folder Path\"={}, Name={}]}}[Content]",
            m_literal(folder),
            m_literal(file)
        );
        let listed = if n >= MAX_ARCHIVES || received > opts.limits.max_bytes {
            Err(Error::UnsupportedSource(
                "the folder's first archives only are opened to list their files: open this one by itself"
                    .into(),
            ))
        } else {
            let listed = list_value(&one, content, &stem(file), &mut left, (opts, nav));
            if let Value::Binary(b) = content
                && b.unread().is_none()
            {
                received = received.saturating_add(b.get().map_or(0, |b| b.len()));
            }
            listed
        };
        match listed {
            Ok(mut listed) => {
                for i in &mut listed.items {
                    i.name = format!("{name} {}", i.name);
                }
                out.append(listed);
            }
            Err(e) => out.append(Listed::from(vec![NavItem {
                name,
                kind: "File".into(),
                m: let_text(&archive_steps(&one), "Files"),
                hidden: false,
                error: Some(e.to_string()),
            }])),
        }
    }
    out
}

/// The items of the archive `v`, what the expression `source` gives: those of each file, in the archive's
/// order, then its CSV files appended when they have the same headers. A file that cannot be read keeps a
/// place, with why.
pub(super) fn list_value(
    source: &str,
    v: &Value,
    archive: &str,
    left: &mut u64,
    (opts, nav): (&SourceOptions, &NavOptions),
) -> Result<Listed, Error> {
    let Value::Binary(bin) = v else {
        return Err(wrong("the source gives no file"));
    };
    let mut opened = Opened::new(source, bin)?;
    let listing = opened.options(opts);
    let opts = &listing;
    let read = opened.read.clone();
    let entries: Vec<Entry> = directory(&mut opened.file)?
        .into_iter()
        // folders, and what macOS adds for itself
        .filter(|e| !e.name.ends_with(['/', '\\']) && !e.name.starts_with("__MACOSX/"))
        .collect();
    if entries.is_empty() {
        return Err(wrong("it holds no file"));
    }
    let mut names = HashSet::new();
    let twice: HashSet<&str> = entries
        .iter()
        .map(|e| e.name.as_str())
        .filter(|n| !names.insert(*n))
        .collect();
    let mut stems = HashSet::new();
    let same_stem: HashSet<String> = entries
        .iter()
        .map(|e| stem(last_part(&e.name)).to_lowercase())
        .filter(|n| !stems.insert(n.clone()))
        .collect();
    let mut out = Listed::default();
    let mut csv: Vec<Vec<u8>> = Vec::new();
    let mut every_csv = true;
    for e in entries.iter().take(MAX_ITEMS) {
        let file = last_part(&e.name);
        let name = match same_stem.contains(&stem(file).to_lowercase()) {
            // two files that only their folder or extension tells apart
            true => e.name.clone(),
            false => stem(file),
        };
        let data = match twice.contains(e.name.as_str()) {
            true => Err("the archive holds two files of this name: extract it, then open it".into()),
            false => unpacked(&mut opened.file, e, left),
        };
        if file.to_ascii_lowercase().ends_with(".csv") {
            match &data {
                Ok(head) => csv.push(head.clone()),
                Err(_) => every_csv = false,
            }
        }
        // the file by its place in the archive: what the items are found with, quicker to read
        let place = format!("Binary.Range({read}, {}, {})", e.start, e.packed);
        let place = match e.method {
            0 => place,
            _ => format!("Binary.Decompress({place}, Compression.Deflate)"),
        };
        let listed = data
            .map_err(Error::UnsupportedSource)
            .and_then(|d| items_of(&place, file, &d, (opts, nav)));
        let before = file_steps(source, &e.name);
        let mut listed = match listed {
            Ok(l) => l,
            Err(e) => Listed::from(vec![NavItem {
                name: name.clone(),
                kind: "File".into(),
                m: let_text(&before, EXTRACTED),
                hidden: false,
                error: Some(e.to_string()),
            }]),
        };
        // the file by its name, as the query keeps it: the archive may change
        let taken_out = |m: &str| {
            let rest = m
                .strip_prefix("let\n")
                .unwrap_or(m)
                .replacen(&place, EXTRACTED, 1);
            let steps: String = before.iter().map(|(n, x)| format!("    {n} = {x},\n")).collect();
            format!("let\n{steps}{rest}")
        };
        let single = listed.items.len() == 1;
        for i in &mut listed.items {
            if i.m.contains(&place) {
                i.m = taken_out(&i.m);
            }
            if single && (entries.len() > 1 || i.kind == "File") {
                i.name.clone_from(&name);
            } else if entries.len() > 1 {
                i.name = format!("{name} {}", i.name);
            }
        }
        for (_, b) in &mut listed.blanked {
            b.m = taken_out(&b.m);
        }
        out.append(listed);
    }
    if every_csv && let Some(d) = appended(archive_steps(&read), archive, &csv, (opts, nav)) {
        let first = out.items.len();
        out.add(finish_checked(d, opts, nav));
        // found in the file kept, read where the archive is
        for i in out.items.iter_mut().skip(first) {
            i.m = i.m.replacen(&read, source, 1);
        }
        for (_, b) in out.blanked.iter_mut().filter(|(i, _)| *i >= first) {
            b.m = b.m.replacen(&read, source, 1);
        }
    }
    out.items.truncate(MAX_ITEMS);
    let kept = out.items.len();
    out.doubts.retain(|(i, _)| *i < kept);
    out.blanked.retain(|(i, _)| *i < kept);
    Ok(out)
}
