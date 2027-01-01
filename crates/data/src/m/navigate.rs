//! The Navigator of Get data: what a local source holds (the sheets and tables of a workbook, a
//! text file, the lists of a JSON file, the tables of an XML document, a Parquet file, the files of
//! a folder, the tables and saved queries of an Access database, the pages and tables of a PDF file, the files of a ZIP archive) and the M query that loads each item, in the shapes Power BI Desktop writes for them (docs/formats/data-sources.md,
//! *Navigator*).
//!
//! Each query reads the source with the file functions of the evaluator (so only under
//! [`SourceOptions::file_roots`]), promotes the first row to headers when it looks like one, and
//! ends with a `Table.TransformColumnTypes` step whose types are detected from the first
//! [`super::entered::DETECT_ROWS`] rows, as Power Query's type detection does. An item whose
//! query does not load (a nested JSON value, a cell the evaluator cannot read) keeps its query
//! and says why in [`NavItem::error`].

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use super::convert::CultureInfo;
use super::entered::{self, EnteredType, m_field, m_literal};
use super::eval::Interp;
use super::value::{Flow, Record, Table, Value};
use crate::linedup::{self, LinedUp};
use crate::textforms::{self, Doubt, Watch};
use crate::value::{self as cv, Culture};
use crate::{CellValue, ColumnData, DataType, Error, SourceOptions, TableData, codepage};

pub mod archive;

/// Most items a source lists.
pub const MAX_ITEMS: usize = 1_000;
/// Bytes of a text file read to find its delimiter and encoding.
const SNIFF_BYTES: usize = 64 * 1024;
/// The same to be sure of the columns of a file lined up with spaces.
const LINED_UP_BYTES: usize = if cfg!(test) { 512 << 10 } else { 8 << 20 };

/// What kind of source a path is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKind {
    /// An Excel workbook (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`) or an OpenDocument sheet (`.ods`).
    Excel,
    /// A delimited text file (`.csv`, `.tsv`, `.txt`, `.prn`).
    Csv,
    /// A JSON file.
    Json,
    /// A folder of files.
    Folder,
    /// A Parquet file (its columns are typed by the file).
    Parquet,
    /// An XML document (its tables as `Xml.Tables` reads them).
    Xml,
    /// An Access database (`.accdb`, `.mdb`): its tables and saved queries, typed by the file.
    Access,
    /// A SQLite database file (`.db`, `.sqlite`, `.sqlite3`, `.db3`): its tables and views
    /// through `Odbc.DataSource` with a SQLite driver, typed by the declared columns.
    Sqlite,
    /// A DuckDB database file (`.duckdb`, `.ddb`): its schemas' tables and views through
    /// `Odbc.DataSource` with DuckDB's driver, typed by the file.
    DuckDb,
    /// A PDF file: its pages and the tables found in them, as `Pdf.Tables` lists them.
    Pdf,
    /// A web page saved on the disk (`.html`): its tables.
    Html,
    /// A ZIP archive (`.zip`): the items of each file in it.
    Zip,
}

impl NavKind {
    pub const ALL: [NavKind; 12] = [
        NavKind::Excel,
        NavKind::Csv,
        NavKind::Json,
        NavKind::Folder,
        NavKind::Parquet,
        NavKind::Xml,
        NavKind::Access,
        NavKind::Sqlite,
        NavKind::DuckDb,
        NavKind::Pdf,
        NavKind::Html,
        NavKind::Zip,
    ];

    /// The name in commands (`excel`, `csv`, `json`, `folder`, `parquet`, `xml`, `access`,
    /// `sqlite`, `duckdb`, `pdf`, `html`, `zip`).
    pub fn name(self) -> &'static str {
        match self {
            NavKind::Excel => "excel",
            NavKind::Csv => "csv",
            NavKind::Json => "json",
            NavKind::Folder => "folder",
            NavKind::Parquet => "parquet",
            NavKind::Xml => "xml",
            NavKind::Access => "access",
            NavKind::Sqlite => "sqlite",
            NavKind::DuckDb => "duckdb",
            NavKind::Pdf => "pdf",
            NavKind::Html => "html",
            NavKind::Zip => "zip",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "excel" | "xlsx" | "workbook" => NavKind::Excel,
            "csv" | "text" | "txt" => NavKind::Csv,
            "json" => NavKind::Json,
            "folder" => NavKind::Folder,
            "parquet" => NavKind::Parquet,
            "xml" => NavKind::Xml,
            "access" | "accdb" | "mdb" => NavKind::Access,
            "sqlite" | "sqlite3" | "db3" => NavKind::Sqlite,
            "duckdb" | "ddb" => NavKind::DuckDb,
            "pdf" => NavKind::Pdf,
            "html" | "htm" => NavKind::Html,
            "zip" => NavKind::Zip,
            _ => return None,
        })
    }

    /// The kind a file's extension says (`None`: an extension no kind reads).
    pub fn from_extension(path: &str) -> Option<Self> {
        let ext = Path::new(unzipped(path))
            .extension()?
            .to_str()?
            .to_ascii_lowercase();
        let packed = unzipped(path).len() < path.len();
        Some(match ext.as_str() {
            "csv" | "tsv" | "txt" | "prn" | "tab" | "dat" | "asc" => NavKind::Csv,
            "json" | "geojson" | "jsonl" | "ndjson" => NavKind::Json,
            "xml" => NavKind::Xml,
            "html" | "htm" | "xhtml" => NavKind::Html,
            // the others are read in place, or are packed already
            _ if packed => return None,
            "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => NavKind::Excel,
            "parquet" => NavKind::Parquet,
            "accdb" | "mdb" => NavKind::Access,
            "db" | "sqlite" | "sqlite3" | "db3" => NavKind::Sqlite,
            "duckdb" | "ddb" => NavKind::DuckDb,
            "pdf" => NavKind::Pdf,
            "zip" => NavKind::Zip,
            _ => return None,
        })
    }
}

/// Options of [`navigate`].
#[derive(Debug, Clone, Default)]
pub struct NavOptions {
    /// A text file's delimiter; `None`: found from the first line (comma, semicolon, tab or
    /// pipe).
    pub delimiter: Option<char>,
    /// Where each column of a text file starts, in characters, in place of a delimiter; the first is 0.
    pub starts: Option<Vec<usize>>,
    /// Skip type detection: the queries end at the headers.
    pub no_types: bool,
    /// The culture the source's texts are written in, which the type step then names; `None`: the
    /// queries' ([`SourceOptions::culture`]).
    pub culture: Option<String>,
    /// A text file's code page; `None`: found from its first bytes ([`codepage::sniff`]).
    pub code_page: Option<i64>,
    /// The first and the last page of a PDF file to read; `None`: all, to the end.
    pub pages: Option<(u32, Option<u32>)>,
}

impl NavOptions {
    fn culture<'a>(&'a self, opts: &'a SourceOptions) -> &'a str {
        let told = self.culture.as_deref().or(opts.culture.as_deref());
        told.unwrap_or("en-US")
    }
}

/// The items of a source, and what deserves a look in those read from text files.
#[derive(Debug, Clone, Default)]
pub struct Listed {
    pub items: Vec<NavItem>,
    /// Remarks, each with the place of its item.
    pub doubts: Vec<(usize, Doubt)>,
    /// The items with marks for a missing value, by place, once those are blank.
    pub blanked: Vec<(usize, Blanked)>,
}

/// An item with its marks for a missing value (`NA`, `-`, `..`) made blank.
#[derive(Debug, Clone, PartialEq)]
pub struct Blanked {
    /// The M query that loads it: the item's, the marks replaced by null, their columns typed.
    pub m: String,
    /// What is left to remark then.
    pub doubts: Vec<Doubt>,
}

impl From<Vec<NavItem>> for Listed {
    fn from(items: Vec<NavItem>) -> Self {
        Self {
            items,
            ..Self::default()
        }
    }
}

impl Listed {
    fn add(&mut self, f: Finished) {
        let place = self.items.len();
        self.items.push(f.item);
        self.doubts.extend(f.doubts.into_iter().map(|d| (place, d)));
        self.blanked.extend(f.blank.map(|b| (place, b)));
    }

    /// The items of `more` after these.
    fn append(&mut self, mut more: Listed) {
        let first = self.items.len();
        self.items.append(&mut more.items);
        self.doubts
            .extend(more.doubts.into_iter().map(|(i, d)| (first + i, d)));
        self.blanked
            .extend(more.blanked.into_iter().map(|(i, b)| (first + i, b)));
    }

    /// The first `n` items.
    fn truncate(&mut self, n: usize) {
        self.items.truncate(n);
        self.doubts.retain(|(i, _)| *i < n);
        self.blanked.retain(|(i, _)| *i < n);
    }
}

/// Most rows of a text file checked against the types detected from its first ones.
pub const CHECKED_ROWS: usize = 100_000;
/// Most rows of a local file looked at for decimals in its columns of whole numbers: past them the load says
/// which column loses some.
const CHECKED_DECIMALS: usize = 10_000_000;
/// The same as [`CHECKED_ROWS`] for files appended, which are read whole.
const CHECKED_APPENDED: usize = 5_000;
/// The same for a source behind a connector, whose rows are read once and held.
const CHECKED_FETCHED: usize = 20_000;
/// The same for an item of a workbook, whose first rows are read apart from the rest.
const CHECKED_WORKBOOK: usize = 5_000;

/// One item of a source.
#[derive(Debug, Clone, PartialEq)]
pub struct NavItem {
    /// The item's name, also the table name Desktop gives it.
    pub name: String,
    /// `Sheet`, `Table`, `DefinedName` (a workbook), `File` (a text file), `List`, `Record` (JSON),
    /// `Table` (an XML element path), `Folder`, `Combined` (a folder's text files appended),
    /// `Table` and `View` (an Access database's tables and saved queries, a SQLite database's
    /// tables and views).
    pub kind: String,
    /// The M query that loads it.
    pub m: String,
    pub hidden: bool,
    /// Why the query does not load, when it does not.
    pub error: Option<String>,
}

/// An item before its query is finished: let steps (name, expression), in order.
struct Draft {
    name: String,
    kind: &'static str,
    steps: Vec<(String, String)>,
    hidden: bool,
    /// The columns of lists its last step removes, so that it loads.
    left_out: Vec<String>,
    /// The lines of a text file above its table, the first and how many.
    skipped: Option<(String, usize)>,
    /// The first line of a file lined up with spaces and the columns it is cut into, or a line whose value
    /// one of the cuts goes through, its number and how many there are.
    cut: Option<(String, usize, Option<usize>)>,
}

/// The items of the source at `path` (a file, or a folder for [`NavKind::Folder`]); file access
/// only under `opts.file_roots`. Runs on the evaluator's own thread.
pub fn navigate(
    kind: NavKind,
    path: &str,
    opts: &SourceOptions,
    nav: &NavOptions,
) -> Result<Vec<NavItem>, Error> {
    list(kind, path, opts, nav).map(|l| l.items)
}

/// [`navigate`], with the remarks on what text files hold.
pub fn list(kind: NavKind, path: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Listed, Error> {
    let (path, opts, nav) = (path.to_string(), opts.clone(), nav.clone());
    super::on_eval_thread(move || run(kind, &path, &opts, &nav))
}

/// The items of the file `file` that the expression `binary` gives (Combine files' example file, a
/// query of `opts.shared`), each `m` reading `binary` in the place of a path.
pub fn binary_items(
    binary: &str,
    file: &str,
    opts: &SourceOptions,
    nav: &NavOptions,
) -> Result<Listed, Error> {
    let kind = NavKind::from_extension(file);
    if database_file(file) {
        return Err(Error::UnsupportedSource(
            "a database is read from a file of its own only: give its path".into(),
        ));
    }
    if NavKind::from_extension(file).is_none() {
        return Err(Error::UnsupportedSource(
            "a file with this extension is not read: filter the list to the files to combine first".into(),
        ));
    }
    let (binary, file, opts, nav) = (binary.to_string(), file.to_string(), opts.clone(), nav.clone());
    super::on_eval_thread(move || {
        let (_, v) = value_of(&binary, &opts)?;
        if kind == Some(NavKind::Zip) {
            return archive::items_of_each(&binary, &file, &v, (&opts, &nav));
        }
        let head = bytes_head(&v, SNIFF_BYTES)?;
        archive::items_of(&binary, &file, &head, (&opts, &nav))
    })
}

/// Whether `file` is a database that a driver reads where it is, not from its bytes.
pub fn database_file(file: &str) -> bool {
    matches!(
        NavKind::from_extension(file),
        Some(NavKind::Sqlite | NavKind::DuckDb)
    )
}

/// The items of the database file `path`, their queries reading the path that the M expression `given` is
/// (Combine files: the function's parameter).
pub fn database_file_items(
    given: &str,
    path: &str,
    opts: &SourceOptions,
    nav: &NavOptions,
) -> Result<Listed, Error> {
    let kind = NavKind::from_extension(path);
    let (connection, drivers, fallback) = match kind {
        Some(NavKind::Sqlite) => (
            sqlite_connection(path),
            super::sources::SQLITE_DRIVERS,
            "SQLite3 ODBC Driver",
        ),
        Some(NavKind::DuckDb) => (
            duckdb_connection(path),
            super::sources::DUCKDB_DRIVERS,
            "DuckDB Driver",
        ),
        _ => return Err(Error::UnsupportedSource("not a database file".into())),
    };
    let written = m_literal(&connection);
    let driver = drivers.first().copied().unwrap_or(fallback);
    let start = m_literal(&format!("driver={{{driver}}};database={{"));
    let read = format!("{start} & Text.Replace({given}, \"}}\", \"}}}}\") & \"}}\"");
    let mut listed = list(kind.unwrap_or(NavKind::Sqlite), path, opts, nav)?;
    let items = listed.items.iter_mut().map(|i| &mut i.m);
    for m in items.chain(listed.blanked.iter_mut().map(|(_, b)| &mut b.m)) {
        *m = m.replacen(&written, &read, 1);
    }
    Ok(listed)
}

fn run(kind: NavKind, path: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Listed, Error> {
    let drafts = match kind {
        // (a page that a program saved under a workbook's name, as many do)
        NavKind::Excel => match excel(path, opts) {
            Err(e) => match looks_like_html(&head_bytes(path, opts)?) {
                true => html_drafts(&contents(path), path, opts)?,
                false => return Err(e),
            },
            Ok(drafts) => drafts,
        },
        NavKind::Csv => vec![csv(path, opts, nav)?],
        NavKind::Json => json(path, opts)?,
        NavKind::Folder => return folder(path, opts, nav),
        NavKind::Xml => xml(path, opts)?,
        NavKind::Pdf => pdf(path, opts, nav)?,
        NavKind::Html => html_drafts(&contents(path), path, opts)?,
        NavKind::Zip => return archive::list(path, opts, nav),
        NavKind::Access => {
            // the file types its columns: no detected-type step
            let typed = NavOptions {
                no_types: true,
                ..nav.clone()
            };
            return Ok(Listed::from(
                access(path, opts)?
                    .into_iter()
                    .take(MAX_ITEMS)
                    .map(|d| finish(d, opts, &typed))
                    .collect::<Vec<_>>(),
            ));
        }
        NavKind::Sqlite => {
            // the declared columns type it: no detected-type step
            let typed = NavOptions {
                no_types: true,
                ..nav.clone()
            };
            return Ok(Listed::from(
                sqlite(path, opts)?
                    .into_iter()
                    .take(MAX_ITEMS)
                    .map(|d| finish(d, opts, &typed))
                    .collect::<Vec<_>>(),
            ));
        }
        NavKind::DuckDb => {
            // the file types its columns: no detected-type step
            let typed = NavOptions {
                no_types: true,
                ..nav.clone()
            };
            return Ok(Listed::from(
                duckdb(path, opts)?
                    .into_iter()
                    .take(MAX_ITEMS)
                    .map(|d| finish(d, opts, &typed))
                    .collect::<Vec<_>>(),
            ));
        }
        NavKind::Parquet => {
            // the file types its columns: no detected-type step
            let draft = parquet_draft(&contents(path), stem(path));
            let typed = NavOptions {
                no_types: true,
                ..nav.clone()
            };
            return Ok(Listed::from(vec![finish(draft, opts, &typed)]));
        }
    };
    Ok(finished(drafts, opts, nav))
}

/// The items of `drafts`, each finished.
fn finished(drafts: Vec<Draft>, opts: &SourceOptions, nav: &NavOptions) -> Listed {
    let mut out = Listed::default();
    for d in drafts.into_iter().take(MAX_ITEMS) {
        out.add(finish_checked(d, opts, nav));
    }
    out
}

/// The item of a Parquet file.
fn parquet_draft(binary: &str, name: String) -> Draft {
    Draft {
        name,
        kind: "File",
        steps: vec![("Source".into(), format!("Parquet.Document({binary})"))],
        hidden: false,
        left_out: Vec::new(),
        skipped: None,
        cut: None,
    }
}

/// Evaluates `expr` to a value (no shared queries).
fn value_of(expr: &str, opts: &SourceOptions) -> Result<(Interp, Value), Error> {
    value_with_hint(expr, opts, None)
}

/// [`value_of`], the first source call only looking at its first `hint` rows
/// ([`Interp::row_hint`], [`Interp::peek_rows`]).
fn value_with_hint(expr: &str, opts: &SourceOptions, hint: Option<usize>) -> Result<(Interp, Value), Error> {
    let e = super::parser::parse(expr, &opts.limits)?;
    let mut shared = Vec::with_capacity(opts.shared.len());
    for (name, m) in &opts.shared {
        shared.push((
            Rc::from(name.as_str()),
            Rc::new(super::parser::parse(m, &opts.limits)?),
        ));
    }
    let mut interp = Interp::new(opts, shared);
    interp.row_hint = hint;
    interp.peek_rows = hint.is_some();
    match interp.eval(&e, &None) {
        Ok(v) => Ok((interp, v)),
        Err(Flow::Fatal(e)) => Err(e),
        Err(Flow::Err(e)) => Err(Error::Evaluation {
            reason: e.reason.clone(),
            message: e.told(),
        }),
    }
}

fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::Text(t) => Some(t.to_string()),
        _ => None,
    }
}

fn let_text(steps: &[(String, String)], last: &str) -> String {
    let body: Vec<String> = steps.iter().map(|(n, e)| format!("    {n} = {e}")).collect();
    format!("let\n{}\nin\n    {last}", body.join(",\n"))
}

/// The query of the first `rows` rows of the step `last`.
fn head(steps: &[(String, String)], last: &str, rows: usize) -> String {
    let mut s = steps.to_vec();
    s.push(("__bicraft_head".into(), format!("Table.FirstN({last}, {rows})")));
    let_text(&s, "__bicraft_head")
}

/// The first `rows` rows of the step `last`. Those of files of an archive too large to be held are the first
/// the load reads.
fn first_rows(
    steps: &[(String, String)],
    last: &str,
    rows: usize,
    opts: &SourceOptions,
) -> Result<TableData, Error> {
    let read = super::evaluate(&head(steps, last, rows), opts);
    if !matches!(read, Err(Error::LimitExceeded(_)))
        || !steps.iter().any(|(_, e)| e.contains("Binary.Range("))
    {
        return read;
    }
    let mut first: Vec<ColumnData> = Vec::new();
    let mut enough = false;
    let mut sink = |t: TableData, _: &[usize], restart: bool| -> Result<(), Error> {
        if restart {
            first = t
                .columns()
                .iter()
                .map(|c| ColumnData {
                    values: Vec::new(),
                    ..c.clone()
                })
                .collect();
        }
        for (c, more) in first.iter_mut().zip(t.columns()) {
            let left = rows.saturating_sub(c.values.len());
            c.values.extend(more.values.iter().take(left).cloned());
        }
        enough = first.iter().all(|c| c.values.len() >= rows);
        match enough {
            true => Err(Error::LimitExceeded("enough rows".into())),
            false => Ok(()),
        }
    };
    match super::load_m_streamed_counting(&let_text(steps, last), opts, &mut sink) {
        Err(e) if !enough => Err(e),
        _ => TableData::new(first),
    }
}

/// The item's query with its type step (when types are detected and the query loads).
fn finish(d: Draft, opts: &SourceOptions, nav: &NavOptions) -> NavItem {
    finish_checked(d, opts, nav).item
}

/// [`finish`], with the remarks on the texts of a text file or a workbook.
fn finish_checked(d: Draft, opts: &SourceOptions, nav: &NavOptions) -> Finished {
    let culture = nav.culture(opts);
    let last = d.steps.last().map(|(n, _)| n.clone()).unwrap_or_default();
    let plain = let_text(&d.steps, &last);
    let calls = |f: &str| d.steps.iter().any(|(_, e)| e.contains(f));
    let text_file = calls("Csv.Document(");
    let workbook = d.steps.iter().any(|(_, e)| e.starts_with("Excel.Workbook("));
    let local = opts.connectors.is_empty();
    let rows = match d.kind {
        _ if local || workbook || nav.no_types => entered::DETECT_ROWS,
        "Combined" => CHECKED_APPENDED,
        _ => CHECKED_FETCHED,
    };
    let skipped = d.skipped.iter().map(|(line, n)| Doubt::skipped(line, *n));
    let cut = d.cut.iter().map(|(line, n, row)| match row {
        None => Doubt::cut(line, *n),
        Some(row) => Doubt::crossed(line, *row, *n),
    });
    let mut doubts: Vec<Doubt> = skipped
        .chain(cut)
        .chain(d.left_out.iter().map(|c| Doubt::nested(c)))
        .collect();
    let mut item = NavItem {
        name: d.name.clone(),
        kind: d.kind.to_string(),
        m: plain,
        hidden: d.hidden,
        error: None,
    };
    let data: TableData = match first_rows(&d.steps, &last, rows, opts) {
        Ok(data) => data,
        Err(e) => {
            item.error = Some(e.to_string());
            return (item, Vec::new()).into();
        }
    };
    if workbook && data.columns().is_empty() {
        item.error = Some(match d.kind {
            "Sheet" => "the sheet is empty".into(),
            _ => "the range is empty".into(),
        });
        return (item, doubts).into();
    }
    if nav.no_types {
        return (item, doubts).into();
    }
    let mut columns = typed_columns(&data, culture, text_file);
    if columns.is_empty() {
        return (item, doubts).into();
    }
    // more rows than those types are detected from: a local file's are read block by block, those of a
    // source behind a connector were read above
    let page = d.steps.first().map_or("", |(_, source)| source.as_str());
    let guessed = text_file && nav.code_page.is_none() && page.contains("Encoding=125");
    let start = |columns: &[Typed]| {
        let mut check = Check::new(columns, culture);
        check.quoted = !text_file;
        if guessed {
            check.columns = check.columns.into_iter().map(|w| w.guessed(culture)).collect();
        }
        check
    };
    let check = start(&columns);
    // a workbook's first rows are read once, each cell with its own type: a loaded column of numbers
    // and a text among them (a total's label, `n/a`) holds texts only
    let first = || value_of(&head(&d.steps, &last, CHECKED_WORKBOOK), opts).ok();
    let sheet = if !workbook {
        None
    } else if data.row_count() >= entered::DETECT_ROWS {
        first()
    } else if columns.iter().any(|c| c.ty == EnteredType::Text) {
        first().filter(|(_, v)| matches!(v, Value::Table(t) if footed(t, &mut columns)))
    } else {
        None
    };
    let mut check = if sheet.is_some() { start(&columns) } else { check };
    let read = |check: &mut Check| {
        if workbook {
            match &sheet {
                Some((_, Value::Table(t))) => check.add_cells(t),
                _ => check.add(&data),
            }
            return true;
        }
        if !local {
            check.add(&data);
            return true;
        }
        let rows = match item.kind.as_str() {
            "Combined" => CHECKED_APPENDED,
            // a workbook's texts are looked for in its first rows only
            _ if workbook => CHECKED_WORKBOOK,
            _ => return check.stream(&item.m, opts),
        };
        first_rows(&d.steps, &last, rows, opts)
            .map(|t| check.add(&t))
            .is_ok()
    };
    // the columns whose later rows are of another type are read again as that one
    for _ in 0..CHECKS {
        if workbook && sheet.is_none() {
            check.add(&data);
        } else if !read(&mut check) {
            check = start(&columns);
            check.add(&data);
            break;
        }
        let Some(better) = check.retyped(culture) else {
            break;
        };
        columns = better;
        check = start(&columns);
    }
    if check.rows == 0 {
        read(&mut check);
    }
    if workbook && local && data.row_count() >= entered::DETECT_ROWS {
        decimals_after(&mut columns, &d, opts);
    }
    let seen = if local { check.rows } else { data.row_count() };
    if let Some((row, count)) = check.blank.filter(|_| text_file) {
        doubts.push(Doubt::blank(row, count));
    }
    let watches = settled(&mut columns, check.columns);
    let named = match &nav.culture {
        Some(c) => format!(", {}", m_literal(c)),
        None => String::new(),
    };
    let looked = match d.kind {
        _ if workbook => entered::DETECT_ROWS,
        "Combined" => CHECKED_APPENDED,
        _ if local => CHECKED_ROWS,
        _ => CHECKED_FETCHED,
    };
    // (a local workbook's own numbers are looked at above)
    if seen >= looked && !(workbook && local) {
        decimals_further(&mut columns, &d.steps, (&named, &watches), text_file, opts);
    }
    let steps = type_steps(d.steps.clone(), &columns, &named, None);
    // the detected types must read the first rows; else the query stays untyped
    let last = |steps: &[(String, String)]| steps.last().map(|(n, _)| n.clone()).unwrap_or_default();
    let loads =
        |steps: &[(String, String)]| first_rows(steps, &last(steps), entered::DETECT_ROWS, opts).is_ok();
    if !loads(&steps) {
        return (item, doubts).into();
    }
    item.m = let_text(&steps, &last(&steps));
    let told = nav.culture.is_some();
    let mut blank = None;
    if watches.iter().any(|w| !w.marks().is_empty()) {
        let steps = type_steps(d.steps, &columns, &named, Some(&watches));
        // texts that only look like the numbers beside them are told by their errors
        let mixed = columns.iter().any(|c| c.mixed);
        let first = |s: &[(String, String)]| head(s, &last(s), entered::DETECT_ROWS);
        let clean = || {
            super::load_m_counting_errors(&first(&steps), opts)
                .is_ok_and(|(_, errors)| errors.iter().zip(&columns).all(|(n, c)| *n == 0 || !c.mixed))
        };
        if loads(&steps) && (!mixed || clean()) {
            let of = |(w, c): (&Watch, &Typed)| match c.mixed {
                true => w.clone().of_text(),
                false => w.clone().without_marks(),
            };
            let watches = watches.iter().zip(&columns).map(of).collect();
            let mut doubts = doubts.clone();
            doubts.extend(textforms::doubts(watches, told));
            blank = Some(Blanked {
                m: let_text(&steps, &last(&steps)),
                doubts,
            });
        }
    }
    doubts.extend(remarks_of(&columns, watches, told));
    Finished { item, doubts, blank }
}

/// An item with its remarks, and its query that makes blank the marks for a missing value.
struct Finished {
    item: NavItem,
    doubts: Vec<Doubt>,
    blank: Option<Blanked>,
}

impl From<(NavItem, Vec<Doubt>)> for Finished {
    fn from((item, doubts): (NavItem, Vec<Doubt>)) -> Self {
        Self {
            item,
            doubts,
            blank: None,
        }
    }
}

/// A column as the type step of an item gives it.
#[derive(Debug, Clone, PartialEq)]
struct Typed {
    name: String,
    ty: EnteredType,
    /// Marks for a missing value stand among the values its type was found from: the column is text
    /// unless the query makes them blank.
    marked: bool,
    /// The characters a step replaces before the type step ([`entered::cleaned`]).
    chars: Vec<char>,
    /// The source has numbers and texts in it: the numbers are read here as texts of no culture.
    mixed: bool,
}

/// The columns of `data`, an item's first rows, with the types that the first
/// [`entered::DETECT_ROWS`] have.
fn typed_columns(data: &TableData, culture: &str, text_file: bool) -> Vec<Typed> {
    let mut out = Vec::with_capacity(data.columns().len());
    for (i, c) in data.columns().iter().enumerate() {
        let mut column = Typed {
            name: c.name.clone(),
            ty: entered::infer_column(c.data_type, data.date_kind(i), &c.values, culture)
                .unwrap_or(EnteredType::Text),
            marked: false,
            chars: Vec::new(),
            mixed: false,
        };
        let texts = || {
            let first = c.values.iter().take(entered::DETECT_ROWS);
            first.filter_map(|v| match v {
                CellValue::Text(t) if !t.trim().is_empty() => Some(t.as_str()),
                _ => None,
            })
        };
        if column.ty == EnteredType::Text && c.data_type == DataType::String {
            let values: Vec<&str> = texts().filter(|t| !textforms::missing(t)).collect();
            let found = entered::infer_text_column(&values, culture);
            if found != EnteredType::Text {
                (column.ty, column.marked) = (found, true);
            } else if let Some((ty, chars)) = entered::infer_cleaned(&values, culture) {
                (column.ty, column.chars) = (ty, chars);
                column.marked = texts().any(textforms::missing);
            } else if !text_file && values.len() < texts().count() {
                column.ty = entered::infer_text_column(&values, "");
                column.marked = column.ty != EnteredType::Text;
                column.mixed = column.marked;
            }
        }
        // `"01"` of a source that has numbers too is a code
        if !text_file && column.ty == EnteredType::Whole && texts().any(|t| textforms::zero_first(t.trim())) {
            (column.ty, column.marked) = (EnteredType::Text, false);
        }
        out.push(column);
    }
    out
}

/// A column that would lose a text by its marks being made blank or its characters replaced is text
/// after all.
fn settled(columns: &mut [Typed], watches: Vec<Watch>) -> Vec<Watch> {
    let of = |(c, w): (&mut Typed, Watch)| {
        if (c.marked || !c.chars.is_empty()) && !w.is_sound() {
            c.ty = EnteredType::Text;
            c.marked = false;
            c.chars.clear();
            return w.of_text();
        }
        w
    };
    columns.iter_mut().zip(watches).map(of).collect()
}

/// Gives the columns of `t`, a sheet read whole, whose dates or numbers have a word under them (`Total`) the
/// type of these: the word is told, and left blank by the type step. `true`: some had one.
fn footed(t: &Table, columns: &mut [Typed]) -> bool {
    /// Fewest values over such a word, and most cells it may take.
    const VALUES: usize = 3;
    const WORDS: usize = 2;
    let mut any = false;
    for (i, c) in columns
        .iter_mut()
        .enumerate()
        .filter(|(_, c)| c.ty == EnteredType::Text)
    {
        let (mut days, mut moments, mut whole, mut decimals, mut words) = (0usize, 0usize, 0usize, 0usize, 0);
        let mut footer = true;
        for v in t.rows.iter().filter_map(|r| r.get(i)) {
            let under = words > 0;
            match v {
                Value::Null => continue,
                Value::Text(w) if w.trim().is_empty() => continue,
                Value::Text(w) if !textforms::missing(w) && !w.contains(|c: char| c.is_ascii_digit()) => {
                    words += 1;
                    continue;
                }
                Value::Date(_) => days += 1,
                Value::DateTime(t) if t.rem_euclid(super::eval::TICKS_PER_DAY) == 0 => days += 1,
                Value::DateTime(_) => moments += 1,
                Value::Number(n) if n.f().fract() == 0.0 => whole += 1,
                Value::Number(_) => decimals += 1,
                _ => footer = false,
            }
            footer &= !under;
        }
        if !footer || !(1..=WORDS).contains(&words) {
            continue;
        }
        let ty = match (days + moments, whole + decimals) {
            (VALUES.., 0) if moments == 0 => EnteredType::Date,
            (VALUES.., 0) => EnteredType::DateTime,
            (0, VALUES..) if decimals == 0 => EnteredType::Whole,
            (0, VALUES..) => EnteredType::Number,
            _ => continue,
        };
        (c.ty, c.marked, c.mixed) = (ty, false, false);
        c.chars.clear();
        any = true;
    }
    any
}

/// The remarks on `columns`: a column kept as text for its marks has that one only.
fn remarks_of(columns: &[Typed], watches: Vec<Watch>, told: bool) -> Vec<Doubt> {
    let (kept, others): (Vec<_>, Vec<_>) = columns.iter().zip(watches).partition(|(c, _)| c.marked);
    let mut out: Vec<Doubt> = kept.iter().filter_map(|(c, w)| w.kept(c.ty.name())).collect();
    out.extend(textforms::doubts(
        others.into_iter().map(|(_, w)| w).collect(),
        told,
    ));
    out
}

/// `steps`, then those giving `columns` their types; `marks`: the marks made blank first, met by these.
fn type_steps(
    mut steps: Vec<(String, String)>,
    columns: &[Typed],
    culture: &str,
    marks: Option<&[Watch]>,
) -> Vec<(String, String)> {
    let mut replace = |old: &str, new: &str, by: &str, names: &[&str]| {
        let last = steps.last().map(|(n, _)| n.clone()).unwrap_or_default();
        let call = format!(
            "Table.ReplaceValue({last}, {}, {new}, Replacer.{by}, {})",
            m_visible(old),
            text_list(names.iter().copied())
        );
        // named as the editor names them: Replaced Value, Replaced Value1
        let taken = steps
            .iter()
            .filter(|(n, _)| n.starts_with("#\"Replaced Value"))
            .count();
        let n = if taken == 0 {
            String::new()
        } else {
            taken.to_string()
        };
        steps.push((format!("#\"Replaced Value{n}\""), call));
    };
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for w in marks.unwrap_or_default() {
        for m in w.marks() {
            match groups.iter_mut().find(|(old, _)| old == m) {
                Some((_, names)) => names.push(w.name()),
                None => groups.push((m, vec![w.name()])),
            }
        }
    }
    for (old, names) in &groups {
        replace(old, "null", "ReplaceValue", names);
    }
    let kept = |c: &Typed| c.marked && marks.is_none();
    let mut chars: Vec<char> = columns.iter().flat_map(|c| c.chars.iter().copied()).collect();
    chars.sort_unstable();
    chars.dedup();
    for ch in chars {
        let of = columns.iter().filter(|c| !kept(c) && c.chars.contains(&ch));
        let names: Vec<&str> = of.map(|c| c.name.as_str()).collect();
        if !names.is_empty() {
            let new = m_literal(entered::replacement(ch));
            replace(&ch.to_string(), &new, "ReplaceText", &names);
        }
    }
    let types: Vec<(String, EnteredType)> = columns
        .iter()
        .map(|c| (c.name.clone(), if kept(c) { EnteredType::Text } else { c.ty }))
        .collect();
    let last = steps.last().map(|(n, _)| n.clone()).unwrap_or_default();
    steps.push((
        "#\"Changed Type\"".into(),
        format!(
            "Table.TransformColumnTypes({last},{}{culture})",
            entered::type_list(&types)
        ),
    ));
    steps
}

/// `s` as an M literal whose spaces other than the plain one can be seen.
fn m_visible(s: &str) -> String {
    let hidden = |c: char| c != ' ' && c.is_whitespace() || c == '\u{2212}';
    let mut out = m_literal(s);
    for c in s.chars().filter(|c| hidden(*c) && !c.is_control()) {
        out = out.replace(c, &format!("#({:04X})", u32::from(c)));
    }
    out
}

/// The type that keeps what `ty` drops of a value it takes: the decimals of a number, the time of a day.
fn keeping(ty: EnteredType) -> Option<EnteredType> {
    match ty {
        EnteredType::Whole => Some(EnteredType::Number),
        EnteredType::Date => Some(EnteredType::DateTime),
        _ => None,
    }
}

/// Makes the columns of whole numbers of a workbook's item decimal, and those of dates moments, when its sheet
/// has numbers that are not whole past the first rows (a time is one), which the type would round.
fn decimals_after(columns: &mut [Typed], d: &Draft, opts: &SourceOptions) {
    let file = d.steps.first().and_then(|(_, source)| {
        let book = source.strip_prefix("Excel.Workbook(")?;
        book.strip_suffix(", null, true)")
    });
    let Some((mut interp, file)) = file.and_then(|f| value_of(f, opts).ok()) else {
        return;
    };
    for i in super::lib::source::fractions(&mut interp, &file, &d.name, d.kind) {
        if let Some(c) = columns.get_mut(i) {
            c.ty = keeping(c.ty).unwrap_or(c.ty);
        }
    }
}

/// Makes decimal the columns of whole numbers that have a decimal further than the rows their types were found
/// from, and moments those of dates that have a time of day there: the type would drop it without a word. The rows are read once more, converted as the load does, and
/// none is kept.
fn decimals_further(
    columns: &mut [Typed],
    steps: &[(String, String)],
    (culture, marks): (&str, &[Watch]),
    text_file: bool,
    opts: &SourceOptions,
) {
    let whole: Vec<&str> = columns
        .iter()
        .filter(|c| keeping(c.ty).is_some())
        .map(|c| c.name.as_str())
        .collect();
    if whole.is_empty() {
        return;
    }
    let mut steps = type_steps(steps.to_vec(), columns, culture, Some(marks));
    let mut last = steps.last().map(|(n, _)| n.clone()).unwrap_or_default();
    if text_file {
        // the other columns' texts are passed over
        let kept = format!(
            "Table.SelectColumns({last}, {})",
            text_list(whole.iter().copied())
        );
        last = "__bicraft_whole".into();
        steps.push((last.clone(), kept));
    }
    let trace = crate::stamp::Trace::with_times();
    let opts = SourceOptions {
        trace: Some(trace.clone()),
        ..opts.clone()
    };
    let most = match opts.connectors.is_empty() {
        true => CHECKED_DECIMALS,
        // its answer is held whole
        false => usize::MAX,
    };
    let mut rows = 0usize;
    let mut sink = |t: TableData, _: &[usize], restart: bool| -> Result<(), Error> {
        rows = if restart { 0 } else { rows }.saturating_add(t.row_count());
        match rows >= most {
            true => Err(Error::LimitExceeded("enough rows".into())),
            false => Ok(()),
        }
    };
    // (a query that fails later is the load's to report; what was met until then counts)
    let _ = super::load_m_streamed_counting(&let_text(&steps, &last), &opts, &mut sink);
    let (rounded, timed) = (trace.rounded_columns(), trace.timed_columns());
    for c in columns {
        let lost = match c.ty {
            EnteredType::Whole => rounded.iter().any(|(name, _)| *name == c.name),
            EnteredType::Date => timed.contains(&c.name),
            _ => false,
        };
        if let Some(ty) = keeping(c.ty).filter(|_| lost) {
            c.ty = ty;
        }
    }
}

/// The remarks on the text columns of `data`, which a type step of the culture `culture` reads as
/// `types` (one per column, in order).
pub fn remarks(data: &TableData, types: &[(String, EnteredType)], culture: &str) -> Vec<Doubt> {
    let mut columns: Vec<Typed> = typed_columns(data, culture, true);
    for (c, (_, ty)) in columns.iter_mut().zip(types) {
        // the step given makes nothing blank and replaces nothing
        c.marked &= *ty == EnteredType::Text;
        c.chars.clear();
        if !c.marked {
            c.ty = *ty;
        }
    }
    let mut check = Check::new(&columns, culture);
    check.add(data);
    let watches = settled(&mut columns, check.columns);
    remarks_of(&columns, watches, false)
}

/// Most times the types of a file's columns are checked and changed.
const CHECKS: usize = 3;

/// What the texts of a column say of a type detected from fewer rows.
#[derive(Default)]
struct Seen {
    rows: usize,
    /// The first texts of a column that had none in the rows types are detected from.
    late: Vec<CellValue>,
    /// It has a text in those rows.
    early: bool,
    /// It has a mark for a missing value there.
    marked: bool,
    fraction: bool,
    /// It has a time of day in a column of dates.
    timed: bool,
    code: bool,
}

impl Seen {
    /// The next row's value of a column of type `ty`; `decimal`: the culture's separator; `quoted`: the
    /// source writes its numbers otherwise than its texts; `timed`: whether a text reads as a moment.
    fn add(
        &mut self,
        v: &CellValue,
        ty: EnteredType,
        decimal: char,
        quoted: bool,
        timed: impl Fn(&str) -> bool,
    ) {
        self.rows += 1;
        let text = match v {
            CellValue::Null => return,
            CellValue::Text(t) if t.trim().is_empty() => return,
            CellValue::Text(t) if textforms::missing(t) => {
                self.marked |= self.rows <= entered::DETECT_ROWS;
                return;
            }
            CellValue::Text(t) => Some(t.trim()),
            _ => None,
        };
        match ty {
            EnteredType::Text if self.late.is_empty() && self.rows <= entered::DETECT_ROWS => {
                self.early = true;
            }
            EnteredType::Text if !self.early && self.late.len() < entered::DETECT_ROWS => {
                self.late.push(match text {
                    Some(t) => CellValue::Text(t.to_string()),
                    None => v.clone(),
                });
            }
            EnteredType::Date => {
                self.timed |= match (v, text) {
                    (CellValue::DateTime(x) | CellValue::Real(x), _) => x.fract() != 0.0,
                    (_, Some(t)) => t.contains(':') && timed(t),
                    _ => false,
                };
            }
            EnteredType::Whole => match (v, text) {
                (CellValue::Real(x), _) => self.fraction |= x.fract() != 0.0,
                (_, Some(t)) if quoted && textforms::zero_first(t) => self.code = true,
                (_, Some(t)) if !t.bytes().all(|b| b.is_ascii_digit()) => {
                    self.fraction |= t.contains(decimal);
                    self.code |= is_code(t);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn better(&self, ty: EnteredType, culture: &str) -> EnteredType {
        match ty {
            EnteredType::Text if !self.late.is_empty() => {
                // (values of several types stay texts)
                let all = |is: fn(&CellValue) -> bool| self.late.iter().all(is);
                let of = if all(|v| matches!(v, CellValue::Text(_))) {
                    DataType::String
                } else if all(|v| matches!(v, CellValue::Int(_) | CellValue::Real(_))) {
                    DataType::Double
                } else if all(|v| matches!(v, CellValue::DateTime(_))) {
                    DataType::DateTime
                } else if all(|v| matches!(v, CellValue::Bool(_))) {
                    DataType::Boolean
                } else {
                    return ty;
                };
                entered::infer_column(of, None, &self.late, culture).unwrap_or(ty)
            }
            EnteredType::Whole if self.code => EnteredType::Text,
            EnteredType::Whole if self.fraction => EnteredType::Number,
            EnteredType::Date if self.timed => EnteredType::DateTime,
            _ => ty,
        }
    }
}

/// Whether `t` is a code, not a number nor a mark for a missing one: digits with letters, `-`, `/` or
/// `_` among them (`2A`, `75-01`; not `-5`, `1e5`, `<5` nor `n/a`).
fn is_code(t: &str) -> bool {
    let (mut digit, mut other) = (false, false);
    for (i, b) in t.bytes().enumerate() {
        match b {
            b'0'..=b'9' => digit = true,
            b'-' if i == 0 => {}
            b'a'..=b'z' | b'A'..=b'Z' | b'-' | b'/' | b'_' => other = true,
            _ => return false,
        }
    }
    digit && other && cv::parse_double(t, '.').is_none()
}

/// Reads the texts of a file's columns as its type step will.
struct Check {
    columns: Vec<Watch>,
    /// What each column's texts say of its type.
    seen: Vec<Seen>,
    types: Vec<Typed>,
    info: CultureInfo,
    /// The invariant culture ([`Typed::mixed`]).
    plain: CultureInfo,
    decimal: char,
    /// See [`Seen::add`].
    quoted: bool,
    rows: usize,
    /// The first row with nothing in it, and how many there are.
    blank: Option<(usize, usize)>,
}

impl Check {
    fn new(columns: &[Typed], culture: &str) -> Self {
        let forms = Culture::from_name(culture);
        let of = |c: &Typed| if c.mixed { Culture::INVARIANT } else { forms };
        let watch = |c: &Typed| Watch::new(&c.name, c.ty.data_type(), of(c));
        Self {
            columns: columns.iter().map(watch).collect(),
            seen: columns.iter().map(|_| Seen::default()).collect(),
            types: columns.to_vec(),
            info: CultureInfo::from_name(culture),
            plain: CultureInfo::from_name(""),
            decimal: forms.decimal_separator,
            quoted: false,
            rows: 0,
            blank: None,
        }
    }

    fn add(&mut self, t: &TableData) {
        let empty = |c: &crate::ColumnData, r: usize| match c.values.get(r) {
            None | Some(CellValue::Null) => true,
            Some(CellValue::Text(t)) => t.is_empty(),
            Some(_) => false,
        };
        for r in 0..t.row_count() {
            if t.columns().iter().all(|c| empty(c, r)) {
                let row = self.rows.saturating_add(r).saturating_add(1);
                let (_, count) = self.blank.get_or_insert((row, 0));
                *count = count.saturating_add(1);
            }
        }
        self.rows = self.rows.saturating_add(t.row_count());
        for (i, c) in t.columns().iter().enumerate() {
            for v in &c.values {
                self.cell(i, v, false);
            }
        }
    }

    /// [`Check::add`] of a table of cells that keep their own types.
    fn add_cells(&mut self, t: &Table) {
        self.rows = self.rows.saturating_add(t.rows.len());
        for row in &t.rows {
            for (i, v) in row.iter().enumerate() {
                let v = match v {
                    Value::Text(t) => CellValue::Text(t.to_string()),
                    Value::Number(n) => CellValue::Real(n.f()),
                    Value::Logical(b) => CellValue::Bool(*b),
                    Value::DateTime(t) => CellValue::DateTime(super::convert::ticks_to_days(*t)),
                    Value::Date(d) => CellValue::DateTime(*d as f64),
                    _ => CellValue::Null,
                };
                self.cell(i, &v, true);
            }
        }
    }

    /// The next value of the column at `i`; `own`: with the type its cell has, so that a text is one the
    /// type step reads in its culture, whatever [`Typed::mixed`] says of numbers made texts.
    fn cell(&mut self, i: usize, v: &CellValue, own: bool) {
        let columns = (self.columns.get_mut(i), self.seen.get_mut(i), self.types.get(i));
        let (Some(w), Some(seen), Some(Typed { ty, chars, mixed, .. })) = columns else {
            return;
        };
        let text = match v {
            CellValue::Text(t) => Some(t.as_str()),
            _ => None,
        };
        let culture = if *mixed && !own { &self.plain } else { &self.info };
        let timed = |t: &str| {
            entered::converted(&entered::cleaned(t, chars), EnteredType::DateTime, culture).is_some()
        };
        seen.add(v, *ty, self.decimal, self.quoted, timed);
        w.add(text, |t| {
            entered::converted(&entered::cleaned(t, chars), *ty, culture)
        });
    }

    /// The types of the columns with those the rows read ask for, when one differs: a column blank in
    /// the rows types are detected from gets that of its first values, whole numbers followed by
    /// decimals are numbers, and codes that began as whole numbers (`2`, then `2A`) are texts.
    fn retyped(&self, culture: &str) -> Option<Vec<Typed>> {
        let mut changed = false;
        let mut one = |(seen, c): (&Seen, &Typed)| {
            let ty = seen.better(c.ty, culture);
            if ty == c.ty {
                return c.clone();
            }
            changed = true;
            let text = ty == EnteredType::Text;
            Typed {
                name: c.name.clone(),
                ty,
                marked: !text && (c.marked || seen.marked),
                chars: if text { Vec::new() } else { c.chars.clone() },
                mixed: c.mixed,
            }
        };
        let all: Vec<_> = self.seen.iter().zip(&self.types).map(&mut one).collect();
        changed.then_some(all)
    }

    /// The first [`CHECKED_ROWS`] rows, or a few more, of the untyped query `m`, block by block;
    /// `false`: not read.
    fn stream(&mut self, m: &str, opts: &SourceOptions) -> bool {
        let mut enough = false;
        let mut sink = |t: TableData, _: &[usize], restart: bool| -> Result<(), Error> {
            if restart {
                self.rows = 0;
                self.blank = None;
            }
            self.add(&t);
            if self.rows >= CHECKED_ROWS {
                enough = true;
                return Err(Error::LimitExceeded("enough rows".into()));
            }
            Ok(())
        };
        let read = super::load_m_streamed_counting(m, opts, &mut sink);
        read.is_ok() || enough
    }
}

/// The path of a file compressed with gzip without its `.gz`; another path as it is.
fn unzipped(path: &str) -> &str {
    let at = path.len().saturating_sub(3);
    match (path.get(..at), path.get(at..)) {
        (Some(inner), Some(end)) if end.eq_ignore_ascii_case(".gz") => inner,
        _ => path,
    }
}

fn contents(path: &str) -> String {
    let file = format!("File.Contents({})", m_literal(path));
    if unzipped(path).len() < path.len() {
        format!("Binary.Decompress({file}, Compression.GZip)")
    } else {
        file
    }
}

/// Whether a first row reads as headers: some text, and no number among its values but years in order
/// (`Country,2019,2020,2021`).
fn header_row<'a>(cells: impl IntoIterator<Item = Option<&'a str>>) -> bool {
    let (mut any, mut years, mut others, mut last) = (false, 0usize, false, None);
    for c in cells {
        match c.map(str::trim) {
            Some("") => {}
            Some(t) if cv::parse_double(t, '.').is_some() || cv::parse_double(t, ',').is_some() => {
                let year = t
                    .parse::<u16>()
                    .ok()
                    .filter(|y| t.len() == 4 && (1500..2200).contains(y));
                let rising = year.is_some() && last.is_none_or(|l| year > Some(l));
                others |= !rising;
                years += 1;
                last = year;
            }
            Some(_) => any = true,
            None => return false,
        }
    }
    any && !others && years != 1
}

/// The cells of a row that hold something.
fn filled(row: &[Value]) -> usize {
    row.iter().filter(|v| !v.is_null()).count()
}

/// Whether a sheet's first row stands above its headers, as a title or the names of groups of
/// columns (a merged cell's value is in its first cell only) do: at most half as many cells filled
/// as in a second row of three or more.
fn above_headers(first: &[Value], second: &[Value]) -> bool {
    let under = filled(second);
    under > 2 && filled(first) * 2 <= under
}

/// Rows read to find what comes under a title and its blank rows.
const TITLE_ROWS: usize = 20;

/// Whether a sheet's first row is a title set apart by blank rows: one cell, then a blank row, then
/// a row of several cells.
fn title_over_blank(
    steps: &[(String, String)],
    last: &str,
    (first, second): (&[Value], &[Value]),
    opts: &SourceOptions,
) -> bool {
    if filled(first) != 1 || filled(second) != 0 {
        return false;
    }
    let mut steps = steps.to_vec();
    steps.push((
        "__bicraft_head".into(),
        format!("Table.FirstN({last}, {TITLE_ROWS})"),
    ));
    let Ok((_, Value::Table(t))) = value_of(&let_text(&steps, "__bicraft_head"), opts) else {
        return false;
    };
    let under = t.rows.iter().skip(2).map(|r| filled(r)).find(|n| *n > 0);
    under.is_some_and(|n| n > 1)
}

fn promoted(steps: &mut Vec<(String, String)>) {
    let last = steps.last().map(|(n, _)| n.clone()).unwrap_or_default();
    steps.push((
        "#\"Promoted Headers\"".into(),
        format!("Table.PromoteHeaders({last}, [PromoteAllScalars=true])"),
    ));
}

fn step_name(item: &str, kind: &str) -> String {
    m_field(&format!("{item}_{kind}"))
}

fn excel(path: &str, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    workbook_drafts(workbook_source(&contents(path)), opts)
}

fn workbook_source(binary: &str) -> String {
    format!("Excel.Workbook({binary}, null, true)")
}

/// The items of the workbook `source` (an M expression whose value is `Excel.Workbook`'s
/// navigation table): its sheets, tables and named ranges, each `Source{[Item, Kind]}[Data]`, a
/// sheet's first row promoted when it reads as headers.
fn workbook_drafts(source: String, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    // the first rows of each sheet tell where its headers and its tables are: the rest is not read
    let (_, v) = value_with_hint(&source, opts, Some(BLOCK_ROWS))?;
    let Value::Table(t) = v else {
        return Err(Error::UnsupportedSource(
            "the workbook did not list its sheets".into(),
        ));
    };
    let col = |n: &str| t.index(n);
    let (Some(ci), Some(cd), Some(ck), Some(ch)) = (col("Item"), col("Data"), col("Kind"), col("Hidden"))
    else {
        return Err(Error::UnsupportedSource(
            "the workbook did not list its sheets".into(),
        ));
    };
    let mut out = Vec::new();
    for row in t.rows.iter().take(MAX_ITEMS) {
        let (Some(item), Some(kind)) = (row.get(ci).and_then(text_of), row.get(ck).and_then(text_of)) else {
            continue;
        };
        let kind: &'static str = match kind.as_str() {
            "Sheet" => "Sheet",
            "Table" => "Table",
            "DefinedName" => "DefinedName",
            _ => continue,
        };
        let hidden = matches!(row.get(ch), Some(Value::Logical(true)));
        // a name Excel keeps for itself (a filter's range)
        if hidden && kind == "DefinedName" {
            continue;
        }
        let step = step_name(&item, kind);
        let mut steps = vec![
            ("Source".to_string(), source.clone()),
            (
                step.clone(),
                format!(
                    "Source{{[Item={},Kind={}]}}[Data]",
                    m_literal(&item),
                    m_literal(kind)
                ),
            ),
        ];
        let blocks = match row.get(cd) {
            Some(Value::Table(data)) if kind == "Sheet" => blocks(data),
            _ => Vec::new(),
        };
        let inside: Vec<Draft> = blocks
            .iter()
            .map(|b| b.draft(&item, hidden, &steps, &step))
            .collect();
        if kind != "Table"
            && let Some(Value::Table(data)) = row.get(cd)
            && under_groups(data)
        {
            joined_headers(&mut steps, &step);
        }
        // a sheet's first row is its headers when it reads as one (a table has its own)
        if kind != "Table"
            && let Some(Value::Table(data)) = row.get(cd)
            && let Some(first) = data.rows.first()
            && let Some(second) = data.rows.get(1)
            && !above_headers(first, second)
            && !title_over_blank(&steps, &step, (first, second), opts)
        {
            let texts: Vec<Option<String>> = first
                .iter()
                .map(|v| match v {
                    Value::Text(t) => Some(t.to_string()),
                    Value::Null => Some(String::new()),
                    Value::Number(n) => Some(n.f().to_string()),
                    _ => None,
                })
                .collect();
            if header_row(texts.iter().map(Option::as_deref)) {
                promoted(&mut steps);
            }
        }
        out.push(Draft {
            name: item,
            kind,
            steps,
            hidden,
            left_out: Vec::new(),
            skipped: None,
            cut: None,
        });
        out.extend(inside);
    }
    Ok(out)
}

/// Rows of a sheet looked at for its headers and the tables in it.
const BLOCK_ROWS: usize = 1_000;
/// Most tables offered in one sheet.
const MAX_BLOCKS: usize = 50;

/// Whether the first two rows of a sheet are its headers together: the names of groups of columns, each over the
/// first of them as a merged cell's text is, then those of the columns, which make names that differ.
fn under_groups(t: &Table) -> bool {
    let (Some(first), Some(second), Some(_)) = (t.rows.first(), t.rows.get(1), t.rows.get(2)) else {
        return false;
    };
    if !above_headers(first, second) || filled(first) < 2 {
        return false;
    }
    let texts: Vec<Option<String>> = second.iter().map(header_text).collect();
    if !header_row(texts.iter().map(Option::as_deref)) {
        return false;
    }
    let (mut group, mut seen) = (String::new(), HashSet::new());
    first.iter().zip(&texts).all(|(g, name)| {
        if let Some(g) = header_text(g).filter(|g| !g.is_empty()) {
            group = g;
        }
        let name = format!("{group} {}", name.as_deref().unwrap_or_default());
        !name.trim().is_empty() && seen.insert(name.trim().to_lowercase())
    })
}

/// The text of a cell that may be a header; `None` for a value that no header is.
fn header_text(v: &Value) -> Option<String> {
    match v {
        Value::Text(t) => Some(t.to_string()),
        Value::Null => Some(String::new()),
        Value::Number(n) => Some(n.f().to_string()),
        _ => None,
    }
}

/// The steps that name the columns of `of` by its first two rows ([`under_groups`]), as they are at each refresh.
fn joined_headers(steps: &mut Vec<(String, String)>, of: &str) {
    let mut step = |name: &str, m: String| steps.push((format!("#\"{name}\""), m));
    step(
        "Header Rows",
        format!("Table.FillDown(Table.Transpose(Table.FirstN({of}, 2)), {{\"Column1\"}})"),
    );
    step(
        "Header Names",
        "List.Transform(Table.ToRows(#\"Header Rows\"), each Text.Combine(List.Transform(List.RemoveNulls(_), \
         Text.From), \" \"))"
            .into(),
    );
    step("Removed Top Rows", format!("Table.Skip({of}, 2)"));
    step(
        "Renamed Columns",
        format!(
            "Table.RenameColumns(#\"Removed Top Rows\", List.Zip({{Table.ColumnNames({of}), #\"Header Names\"}}))"
        ),
    );
}

/// A table in a sheet that holds other things: where its headers are and its columns.
struct Block {
    row: usize,
    from: usize,
    columns: Vec<String>,
    /// It takes all the columns of the sheet.
    wide: bool,
}

/// The tables of a sheet that blank rows and blank columns set apart from one another or from a title, a header
/// in each; none when the sheet is one table.
fn blocks(t: &Table) -> Vec<Block> {
    let width = t.columns.len();
    let blank = |r: &[Value]| filled(r) == 0;
    let rows = &t.rows;
    let mut out: Vec<Block> = Vec::new();
    let mut at = 0;
    while at < rows.len() && out.len() < MAX_BLOCKS {
        if rows.get(at).is_none_or(|r| blank(r)) {
            at += 1;
            continue;
        }
        let end = (at..rows.len())
            .find(|r| rows.get(*r).is_none_or(|r| blank(r)))
            .unwrap_or(rows.len());
        let used =
            |c: usize| (at..end).any(|r| rows.get(r).and_then(|r| r.get(c)).is_some_and(|v| !v.is_null()));
        let mut c = 0;
        while c < width {
            if !used(c) {
                c += 1;
                continue;
            }
            let to = (c..width).find(|c| !used(*c)).unwrap_or(width);
            let part = |r: usize| rows.get(r).and_then(|r| r.get(c..to)).unwrap_or_default();
            // the lines of a title over the headers, or beside another table that starts higher
            let mut row = at;
            while row < end && (filled(part(row)) == 0 || above_headers(part(row), part(row + 1))) {
                row += 1;
            }
            let texts: Vec<Option<String>> = part(row).iter().map(header_text).collect();
            let named =
                !texts.is_empty() && texts.iter().all(|t| t.as_deref().is_some_and(|t| !t.is_empty()));
            if to - c >= 2
                && end.saturating_sub(row) >= 2
                && named
                && header_row(texts.iter().map(Option::as_deref))
            {
                let of = t.columns.get(c..to).unwrap_or_default();
                out.push(Block {
                    row,
                    from: c,
                    columns: of.iter().map(|c| c.name.to_string()).collect(),
                    wide: to - c == width,
                });
            }
            c = to;
        }
        at = end;
    }
    // the sheet itself is that one, or its headers are over two rows
    match out.as_slice() {
        [one] if one.row == 0 || (one.row == 1 && under_groups(t)) => Vec::new(),
        _ => out,
    }
}

impl Block {
    /// Its item: named by the sheet and where it starts there, down to the first row that is blank.
    fn draft(&self, sheet: &str, hidden: bool, steps: &[(String, String)], of: &str) -> Draft {
        let mut steps = steps.to_vec();
        let mut last = of.to_string();
        let mut step = |name: &str, m: &dyn Fn(&str) -> String| {
            let made = format!("#\"{name}\"");
            steps.push((made.clone(), m(&last)));
            last = made;
        };
        if self.row > 0 {
            step("Removed Top Rows", &|t| format!("Table.Skip({t}, {})", self.row));
        }
        if !self.wide {
            let names = text_list(self.columns.iter().map(String::as_str));
            step("Removed Other Columns", &|t| {
                format!("Table.SelectColumns({t}, {names})")
            });
        }
        step("Kept First Rows", &|t| {
            format!("Table.FirstN({t}, each List.NonNullCount(Record.FieldValues(_)) > 0)")
        });
        promoted(&mut steps);
        Draft {
            name: format!("{sheet} {}{}", column_letters(self.from), self.row + 1),
            kind: "Suggested",
            steps,
            hidden,
            left_out: Vec::new(),
            skipped: None,
            cut: None,
        }
    }
}

/// The letters of a sheet's column, `A` for 0.
fn column_letters(column: usize) -> String {
    let (mut n, mut out) = (column.saturating_add(1), Vec::new());
    while n > 0 {
        let digit = u8::try_from((n - 1) % 26).unwrap_or(0);
        out.push(char::from(b'A' + digit));
        n = (n - 1) / 26;
    }
    out.iter().rev().collect()
}

/// The source call of a PDF file, as the Navigator writes it (docs/formats/pdf.md).
pub fn pdf_source(path: &str) -> String {
    pdf_call(&contents(path), None)
}

fn pdf_call(binary: &str, pages: Option<(u32, Option<u32>)>) -> String {
    let of = match pages {
        None => String::new(),
        Some((first, None)) => format!(", StartPage={first}"),
        Some((first, Some(last))) => format!(", StartPage={first}, EndPage={last}"),
    };
    format!("Pdf.Tables({binary}, [Implementation=\"1.3\"{of}])")
}

/// The pages (`Page`) and the tables found in them (`Table`) of a PDF file, each
/// `Source{[Id=…]}[Data]` in a step named after its id, its first row promoted when it reads as
/// headers (docs/formats/pdf.md).
fn pdf(path: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Vec<Draft>, Error> {
    pdf_drafts(pdf_call(&contents(path), nav.pages), opts)
}

fn pdf_drafts(source: String, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    let (_, v) = value_with_hint(&source, opts, Some(2))?;
    let listed = || Error::UnsupportedSource("the PDF file did not list its pages".into());
    let Value::Table(t) = v else {
        return Err(listed());
    };
    let (Some(ci), Some(ck), Some(cd)) = (t.index("Id"), t.index("Kind"), t.index("Data")) else {
        return Err(listed());
    };
    let mut out = Vec::new();
    for row in t.rows.iter().take(MAX_ITEMS) {
        let (Some(id), Some(kind)) = (row.get(ci).and_then(text_of), row.get(ck).and_then(text_of)) else {
            continue;
        };
        let kind: &'static str = match kind.as_str() {
            "Page" => "Page",
            "Table" => "Table",
            _ => continue,
        };
        let step = m_field(&id);
        let mut steps = vec![
            ("Source".to_string(), source.clone()),
            (step, format!("Source{{[Id={}]}}[Data]", m_literal(&id))),
        ];
        if let Some(Value::Table(data)) = row.get(cd)
            && let Some(first) = data.rows.first()
            && data.rows.len() > 1
        {
            let texts: Vec<Option<String>> = first
                .iter()
                .map(|v| match v {
                    Value::Text(t) => Some(t.to_string()),
                    Value::Null => Some(String::new()),
                    _ => None,
                })
                .collect();
            if header_row(texts.iter().map(Option::as_deref)) {
                promoted(&mut steps);
            }
        }
        out.push(Draft {
            name: id,
            kind,
            steps,
            hidden: false,
            left_out: Vec::new(),
            skipped: None,
            cut: None,
        });
    }
    Ok(out)
}

/// The source call of a Python or R script: `Python.Execute(script)` or `R.Execute(script)`
/// (docs/formats/scripts.md).
pub fn script_source(function: &str, script: &str) -> String {
    format!("{function}({})", m_literal(script))
}

/// The Navigator of a Python or R script (`function` `Python.Execute` or `R.Execute`,
/// docs/formats/scripts.md): the data frames it leaves, each `Source{[Name=…]}[Value]` in a step
/// named after it. The script runs once here, through the connector `opts.connectors` holds
/// (callers allow it); each item's query runs it again when previewed or loaded.
pub fn script(function: &str, script: &str, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    let source = script_source(function, script);
    let t = super::load_m_with(&format!("Table.SelectColumns({source}, {{\"Name\"}})"), opts)?;
    let mut out = Vec::new();
    for i in 0..t.row_count().min(MAX_ITEMS) {
        let Some(crate::CellValue::Text(name)) = t.column("Name").and_then(|c| c.values.get(i)) else {
            continue;
        };
        let step = m_field(name);
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (
                step.clone(),
                format!("Source{{[Name={}]}}[Value]", m_literal(name)),
            ),
        ];
        out.push(NavItem {
            name: name.clone(),
            kind: "Table".into(),
            m: let_text(&steps, &step),
            hidden: false,
            error: None,
        });
    }
    Ok(out)
}

/// The source call of an Access database file, as the Navigator writes it.
pub fn access_source(path: &str) -> String {
    access_call(&contents(path))
}

fn access_call(binary: &str) -> String {
    format!("Access.Database({binary}, [CreateNavigationProperties=true])")
}

/// The tables (`Table`) and saved queries (`View`) of an Access database, each with the
/// navigation step `Source{[Schema="",Item=…]}[Data]` named `_item` (the `schema_item` step of
/// the other database Navigators, Access having no schemas). Only the catalog is read here:
/// `Access.Database` reads a table when its `Data` is used, so each item's preview reads its own.
fn access(path: &str, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    access_drafts(access_source(path), opts)
}

fn access_drafts(source: String, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    let (_, v) = value_of(&source, opts)?;
    let listed = || Error::UnsupportedSource("the Access database did not list its tables".into());
    let Value::Table(t) = v else {
        return Err(listed());
    };
    let (Some(ci), Some(ck)) = (t.index("Item"), t.index("Kind")) else {
        return Err(listed());
    };
    let mut out = Vec::new();
    for row in t.rows.iter().take(MAX_ITEMS) {
        let (Some(item), Some(kind)) = (row.get(ci).and_then(text_of), row.get(ck).and_then(text_of)) else {
            continue;
        };
        let kind: &'static str = match kind.as_str() {
            "Table" => "Table",
            "View" => "View",
            _ => continue,
        };
        let step = m_field(&format!("_{item}"));
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (
                step,
                format!("Source{{[Schema=\"\",Item={}]}}[Data]", m_literal(&item)),
            ),
        ];
        out.push(Draft {
            name: item,
            kind,
            steps,
            hidden: false,
            left_out: Vec::new(),
            skipped: None,
            cut: None,
        });
    }
    Ok(out)
}

/// The ODBC connection string of a SQLite database file, as BIcraft's Get data writes it: the
/// first of [`super::sources::SQLITE_DRIVERS`] and the path (in braces when it holds `;`, `{` or
/// `}`, a `}` doubled).
pub fn sqlite_connection(path: &str) -> String {
    file_connection(super::sources::SQLITE_DRIVERS, "SQLite3 ODBC Driver", path)
}

/// The ODBC connection string of the database file `path` for the first of `drivers`.
fn file_connection(drivers: &[&str], fallback: &str, path: &str) -> String {
    let driver = drivers.first().copied().unwrap_or(fallback);
    let database = if path.contains([';', '{', '}']) || path != path.trim() {
        format!("{{{}}}", path.replace('}', "}}"))
    } else {
        path.to_string()
    };
    format!("driver={{{driver}}};database={database}")
}

/// The source call of a SQLite database file, as Desktop's ODBC Navigator writes it with a
/// SQLite ODBC driver installed.
pub fn sqlite_source(path: &str) -> String {
    format!(
        "Odbc.DataSource({}, [HierarchicalNavigation=true])",
        m_literal(&sqlite_connection(path))
    )
}

/// The tables (`Table`) and views (`View`) of a SQLite database, each with the navigation step
/// `<name>_Table = Source{[Name=…,Kind="Table"]}[Data]` (`_View` for a view), the shape of
/// Desktop's ODBC Navigator with hierarchical navigation for a driver without catalogs or
/// schemas. Only the schema is read here; each item's preview reads its own rows, and a view
/// BIcraft does not run has `error`.
fn sqlite(path: &str, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    let source = sqlite_source(path);
    let (_, v) = value_of(&source, opts)?;
    let listed = || Error::UnsupportedSource("the SQLite database did not list its tables".into());
    let Value::Table(t) = v else {
        return Err(listed());
    };
    let (Some(cn), Some(ck)) = (t.index("Name"), t.index("Kind")) else {
        return Err(listed());
    };
    let mut out = Vec::new();
    for row in t.rows.iter().take(MAX_ITEMS) {
        let (Some(name), Some(kind)) = (row.get(cn).and_then(text_of), row.get(ck).and_then(text_of)) else {
            continue;
        };
        let kind: &'static str = match kind.as_str() {
            "Table" => "Table",
            "View" => "View",
            _ => continue,
        };
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (
                m_field(&format!("{name}_{kind}")),
                format!("Source{{[Name={},Kind=\"{kind}\"]}}[Data]", m_literal(&name)),
            ),
        ];
        out.push(Draft {
            name,
            kind,
            steps,
            hidden: false,
            left_out: Vec::new(),
            skipped: None,
            cut: None,
        });
    }
    Ok(out)
}

/// The ODBC connection string of a DuckDB database file, as BIcraft's Get data writes it: the
/// first of [`super::sources::DUCKDB_DRIVERS`] and the path (in braces when it holds `;`, `{` or
/// `}`, a `}` doubled).
pub fn duckdb_connection(path: &str) -> String {
    file_connection(super::sources::DUCKDB_DRIVERS, "DuckDB Driver", path)
}

/// The source call of a DuckDB database file, as Desktop's ODBC Navigator writes it with
/// hierarchical navigation.
pub fn duckdb_source(path: &str) -> String {
    format!(
        "Odbc.DataSource({}, [HierarchicalNavigation=true])",
        m_literal(&duckdb_connection(path))
    )
}

/// The rows of a navigation table as (name, kind, data), for the levels of a hierarchical ODBC
/// source.
fn nav_levels(v: &Value) -> Option<Vec<(String, String, Value)>> {
    let Value::Table(t) = v else {
        return None;
    };
    let (cn, ck, cd) = (t.index("Name")?, t.index("Kind")?, t.index("Data")?);
    Some(
        t.rows
            .iter()
            .filter_map(|r| {
                Some((
                    r.get(cn).and_then(text_of)?,
                    r.get(ck).and_then(text_of)?,
                    r.get(cd)?.clone(),
                ))
            })
            .collect(),
    )
}

/// The tables (`Table`) and views (`View`) of a DuckDB database, with one step per level of
/// hierarchical navigation: `<database>_Database`, `<schema>_Schema`, then `<name>_Table` (or
/// `_View`), each `<previous>{[Name=…,Kind=…]}[Data]`. An item whose name another schema also
/// has is named `<schema>.<name>`. Only the catalog is read here; each item's preview reads its
/// own rows, and a view BIcraft does not run has `error`.
fn duckdb(path: &str, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    let source = duckdb_source(path);
    let (_, v) = value_of(&source, opts)?;
    let listed = || Error::UnsupportedSource("the DuckDB database did not list its tables".into());
    let step = |prev: &str, name: &str, kind: &str| {
        format!("{prev}{{[Name={},Kind=\"{kind}\"]}}[Data]", m_literal(name))
    };
    let mut items = Vec::new();
    for (db, db_kind, schemas) in nav_levels(&v).ok_or_else(listed)? {
        if db_kind != "Database" {
            continue;
        }
        for (schema, schema_kind, entries) in nav_levels(&schemas).ok_or_else(listed)? {
            if schema_kind != "Schema" {
                continue;
            }
            for (name, kind, _) in nav_levels(&entries).ok_or_else(listed)? {
                let kind: &'static str = match kind.as_str() {
                    "Table" => "Table",
                    "View" => "View",
                    _ => continue,
                };
                items.push((db.clone(), schema.clone(), name, kind));
                if items.len() >= MAX_ITEMS {
                    break;
                }
            }
        }
    }
    let mut out = Vec::new();
    for (db, schema, name, kind) in &items {
        let shared = items
            .iter()
            .filter(|(_, _, n, _)| n.eq_ignore_ascii_case(name))
            .count()
            > 1;
        let (db_step, schema_step) = (
            m_field(&format!("{db}_Database")),
            m_field(&format!("{schema}_Schema")),
        );
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (db_step.clone(), step("Source", db, "Database")),
            (schema_step.clone(), step(&db_step, schema, "Schema")),
            (m_field(&format!("{name}_{kind}")), step(&schema_step, name, kind)),
        ];
        out.push(Draft {
            name: if shared {
                format!("{schema}.{name}")
            } else {
                name.clone()
            },
            kind,
            steps,
            hidden: false,
            left_out: Vec::new(),
            skipped: None,
            cut: None,
        });
    }
    Ok(out)
}

/// The start of a file's bytes (at most [`SNIFF_BYTES`]).
fn head_bytes(path: &str, opts: &SourceOptions) -> Result<Vec<u8>, Error> {
    let (_, v) = value_of(&contents(path), opts)?;
    bytes_head(&v, SNIFF_BYTES)
}

fn bytes_head(v: &Value, most: usize) -> Result<Vec<u8>, Error> {
    let flow = |f: Flow| match f {
        Flow::Fatal(e) => e,
        Flow::Err(e) => Error::Evaluation {
            reason: e.reason.clone(),
            message: e.told(),
        },
    };
    // a file is read only as far as the sniffed bytes
    if let Value::Binary(bin) = v {
        let (head, _) = bin.head(most).map_err(flow)?;
        return Ok(head.to_vec());
    }
    let b = super::lib::misc::binary(v).map_err(flow)?;
    Ok(b.get(..b.len().min(most)).unwrap_or_default().to_vec())
}

fn csv_options(delimiter: char, columns: Option<usize>, code_page: i64) -> String {
    let columns = columns.map_or_else(String::new, |n| format!(" Columns={n},"));
    let delimiter = match delimiter {
        textforms::SPACES => String::new(),
        d => d.to_string(),
    };
    format!(
        "[Delimiter={},{columns} Encoding={code_page}, QuoteStyle=QuoteStyle.Csv]",
        m_literal(&delimiter)
    )
}

/// `text` without its first `n` lines.
fn after_lines(text: &str, n: usize) -> &str {
    let mut rest = text;
    for _ in 0..n {
        rest = rest.split_once('\n').map_or("", |(_, r)| r);
    }
    rest
}

/// The first record of delimited text, when it reads as headers.
fn csv_header(head: &str, delimiter: char) -> Option<Vec<String>> {
    let (mut fields, mut quoted) = (vec![String::new()], false);
    let mut chars = head.chars();
    for c in chars.by_ref() {
        match c {
            '"' => quoted = !quoted,
            '\n' if !quoted => break,
            c if c == delimiter && !quoted => fields.push(String::new()),
            c => {
                if let Some(f) = fields.last_mut() {
                    f.push(c);
                }
            }
        }
    }
    if delimiter == textforms::SPACES {
        let line = fields.concat();
        fields = line.split_whitespace().map(str::to_string).collect();
    }
    // one field with runs of spaces is a line of columns lined up with them
    let lined_up = matches!(fields.as_slice(), [one] if one.trim().contains("  "));
    let header = header_row(fields.iter().map(|f| Some(f.as_str())));
    (header && !lined_up && !chars.as_str().is_empty()).then_some(fields)
}

/// The names of `names` that a model would take for another of them, as it does not mind the case,
/// each with one of its own.
fn same_but_case(names: &[String]) -> Vec<(String, String)> {
    let mut taken: HashSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let (mut exact, mut seen) = (HashSet::new(), HashSet::new());
    let mut out = Vec::new();
    for n in names {
        // the same name again is renamed by the step that promotes the headers
        if !exact.insert(n) || seen.insert(n.to_lowercase()) {
            continue;
        }
        let other = (1..)
            .map(|i| format!("{n}_{i}"))
            .find(|o| taken.insert(o.to_lowercase()));
        out.extend(other.map(|o| (n.clone(), o)));
    }
    out
}

fn rename_step(steps: &mut Vec<(String, String)>, names: &[String]) {
    let pairs: Vec<String> = same_but_case(names)
        .iter()
        .map(|(a, b)| format!("{{{}, {}}}", m_literal(a), m_literal(b)))
        .collect();
    let last = steps.last().map(|(n, _)| n.clone()).unwrap_or_default();
    if !pairs.is_empty() {
        steps.push((
            "#\"Renamed Columns\"".into(),
            format!("Table.RenameColumns({last}, {{{}}})", pairs.join(", ")),
        ));
    }
}

/// The code page and the characters of a text file's first bytes, and its delimiter.
fn sniffed(head: &[u8], tab: bool, culture: &str, nav: &NavOptions) -> (i64, String, char) {
    let code_page = nav.code_page.unwrap_or_else(|| match head.len() < SNIFF_BYTES {
        true => codepage::sniff_whole(head, culture),
        false => codepage::sniff(head, culture),
    });
    let text = super::lib::misc::decode(head, Some(code_page as f64))
        .unwrap_or_else(|_| String::from_utf8_lossy(head).into_owned());
    let text = textforms::with_line_feeds(text);
    let delimiter = nav.delimiter.unwrap_or_else(|| {
        if tab && text.contains('\t') {
            '\t'
        } else {
            textforms::delimiter(&text)
        }
    });
    (code_page, text, delimiter)
}

fn stem(path: &str) -> String {
    Path::new(unzipped(path))
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Query")
        .to_string()
}

fn csv(path: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Draft, Error> {
    let head = head_bytes(path, opts)?;
    let tab = Path::new(unzipped(path))
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tsv"));
    Ok(csv_draft(&contents(path), &head, stem(path), tab, (opts, nav)))
}

/// A text source read by `Csv.Document(binary, …)`, from the start of its bytes.
fn csv_draft(
    binary: &str,
    head: &[u8],
    name: String,
    tab: bool,
    (opts, nav): (&SourceOptions, &NavOptions),
) -> Draft {
    let (code_page, text, delimiter) = sniffed(head, tab, nav.culture(opts), nav);
    if let Some(starts) = &nav.starts {
        let mut draft = lined_up_draft(binary, &text, name, code_page, &linedup::at(&text, starts));
        draft.cut = None;
        return draft;
    }
    // (the commas of numbers lined up with spaces cut each line into as many parts too)
    if nav.delimiter.is_none()
        && (!textforms::cuts(&text, delimiter) || (delimiter == ',' && textforms::commas_in_numbers(&text)))
        && let Some(found) = lined_up(binary, &text, head.len(), code_page, opts)
    {
        return lined_up_draft(binary, &text, name, code_page, &found);
    }
    let start = textforms::start(&text, delimiter);
    let options = csv_options(delimiter, start.columns, code_page);
    let mut steps = vec![("Source".to_string(), format!("Csv.Document({binary},{options})"))];
    if start.skip > 0 {
        let step = format!("Table.Skip(Source, {})", start.skip);
        steps.push(("#\"Removed Top Rows\"".into(), step));
    }
    if let Some(names) = csv_header(after_lines(&text, start.skip), delimiter) {
        promoted(&mut steps);
        rename_step(&mut steps, &names);
    }
    let mut above = text.lines().take(start.skip);
    let line = above.find(|l| !l.trim().is_empty() && !l.starts_with("sep="));
    Draft {
        name,
        kind: "File",
        steps,
        hidden: false,
        left_out: Vec::new(),
        skipped: line.map(|l| (l.to_string(), start.skip)),
        cut: None,
    }
}

/// The columns of a text file lined up with spaces, whose first `read` bytes are `text`: found there, and
/// the same in its first [`LINED_UP_BYTES`], where one longer value would be cut in two.
fn lined_up(binary: &str, text: &str, read: usize, code_page: i64, opts: &SourceOptions) -> Option<LinedUp> {
    let found = linedup::find(text, read < SNIFF_BYTES)?;
    if read < SNIFF_BYTES {
        return Some(found);
    }
    let (_, v) = value_of(binary, opts).ok()?;
    let bytes = bytes_head(&v, LINED_UP_BYTES).ok()?;
    let text = super::lib::misc::decode(&bytes, Some(code_page as f64)).ok()?;
    let text = textforms::with_line_feeds(text);
    let mut found = linedup::find(&text, bytes.len() < LINED_UP_BYTES)?;
    if let (Value::Binary(bin), false) = (&v, bytes.len() < LINED_UP_BYTES) {
        found.crossed = crossed(bin, &found.starts, code_page);
    }
    Some(found)
}

/// The first line of the file `bin` whose value goes over one of the cuts `starts`, its number and how many
/// there are, past the start they were found in.
fn crossed(bin: &super::value::Bin, starts: &[usize], code_page: i64) -> Option<(String, usize, usize)> {
    use std::io::BufRead;
    // (a line end of UTF-16 is not one byte)
    let file = bin.origin().filter(|_| !matches!(code_page, 1200 | 1201))?;
    let mut lines = std::io::BufReader::with_capacity(1 << 18, file.reader(MOST_CROSSED).ok()?);
    let (mut out, mut line, mut row) = (None, Vec::new(), 0usize);
    loop {
        line.clear();
        // (one longer than a cell may be is the load's to refuse)
        let read = std::io::Read::take(&mut lines, 1 << 20).read_until(b'\n', &mut line);
        if !matches!(read, Ok(1..)) {
            return out;
        }
        row = row.saturating_add(1);
        let text = super::lib::misc::decode_part(&line, Some(code_page))?;
        if linedup::crosses(&text, starts) {
            let (_, _, count) = out.get_or_insert_with(|| (text.trim_end().to_string(), row, 0usize));
            *count = count.saturating_add(1);
        }
    }
}

/// Most bytes of a file looked at for values that go over its cuts.
const MOST_CROSSED: u64 = 1 << 30;

/// The item of such a file: its lines cut at positions, the spaces around each value removed.
fn lined_up_draft(binary: &str, text: &str, name: String, code_page: i64, found: &LinedUp) -> Draft {
    let n = found.starts.len();
    let starts: Vec<String> = found.starts.iter().map(usize::to_string).collect();
    let source = format!(
        "Csv.Document({binary},[Delimiter={{{}}}, Columns={n}, Encoding={code_page}, QuoteStyle=QuoteStyle.None])",
        starts.join(", ")
    );
    let trims: Vec<String> = (1..=n)
        .map(|i| format!("{{\"Column{i}\", Text.Trim, type text}}"))
        .collect();
    let trimmed = format!("Table.TransformColumns(Source, {{{}}})", trims.join(", "));
    let mut steps = vec![
        ("Source".to_string(), source),
        ("#\"Trimmed Text\"".to_string(), trimmed),
    ];
    if let Some(names) = &found.names {
        promoted(&mut steps);
        if found.ruled {
            let step = "Table.Skip(#\"Promoted Headers\", 1)";
            steps.push(("#\"Removed Top Rows\"".into(), step.into()));
        }
        rename_step(&mut steps, names);
    }
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
    Draft {
        name,
        kind: "File",
        steps,
        hidden: false,
        left_out: Vec::new(),
        skipped: None,
        cut: Some(match &found.crossed {
            None => (line.to_string(), n, None),
            Some((line, row, count)) => (line.clone(), *count, Some(*row)),
        }),
    }
}

/// The fields of the records among `values`, in the order they first appear, each with its values, and
/// whether every record has them all.
fn record_fields<'a>(values: impl IntoIterator<Item = &'a Value>) -> (Vec<Field<'a>>, bool) {
    let (mut fields, mut at): (Vec<Field<'a>>, HashMap<&'a str, usize>) = Default::default();
    let mut records = 0usize;
    for v in values {
        let Value::Record(r) = v else { continue };
        records += 1;
        for (name, value) in r.names.iter().zip(&r.values) {
            let i = *at.entry(&**name).or_insert(fields.len());
            match fields.get_mut(i) {
                Some((_, values)) => values.push(value),
                None => fields.push((&**name, vec![value])),
            }
        }
    }
    let same = fields.iter().all(|(_, values)| values.len() == records);
    (fields, same)
}

/// A field or column: its name, and the values it has.
type Field<'a> = (&'a str, Vec<&'a Value>);

fn text_list<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let texts: Vec<String> = names.into_iter().map(m_literal).collect();
    format!("{{{}}}", texts.join(", "))
}

/// Steps ending with a table of columns whose values are known, being made one that loads.
struct Expand<'a> {
    steps: Vec<(String, String)>,
    columns: Vec<(String, Vec<&'a Value>)>,
    left_out: Vec<String>,
}

/// Most columns an item gets from the records inside its rows, and most fields of one of them.
const MAX_EXPANDED: usize = 500;
const MAX_NESTED_FIELDS: usize = 100;

impl<'a> Expand<'a> {
    /// The table of the records `list`, the last of `steps`.
    fn rows(steps: Vec<(String, String)>, fields: Vec<Field<'a>>) -> Self {
        Self {
            steps,
            columns: fields.into_iter().map(|(n, v)| (n.to_string(), v)).collect(),
            left_out: Vec::new(),
        }
    }

    fn step(&mut self, name: &str, call: impl FnOnce(&str) -> String) {
        let last = self.steps.last().map(|(n, _)| n.clone()).unwrap_or_default();
        self.steps.push((unique_step(&self.steps, name), call(&last)));
    }

    /// The column at `i`, of records, as a column per field named after it (`geo.city`); `bare`: by
    /// the field alone when no other column has its name.
    fn expand(&mut self, i: usize, fields: Vec<Field<'a>>, bare: bool) {
        let Some((column, values)) = self.columns.get_mut(i) else {
            return;
        };
        values.clear();
        let column = column.clone();
        let mut taken: HashSet<String> = self.columns.iter().map(|(n, _)| n.to_lowercase()).collect();
        let mut names = Vec::with_capacity(fields.len());
        for (field, _) in &fields {
            let long = format!("{column}.{field}");
            let tries = bare.then(|| field.to_string()).into_iter().chain([long.clone()]);
            let mut more = (1..).map(|n| format!("{long}.{n}"));
            let name = tries
                .into_iter()
                .find(|n| !taken.contains(&n.to_lowercase()))
                .or_else(|| more.find(|n| !taken.contains(&n.to_lowercase())))
                .unwrap_or(long);
            taken.insert(name.to_lowercase());
            names.push(name);
        }
        let (from, to) = (
            text_list(fields.iter().map(|(n, _)| *n)),
            text_list(names.iter().map(String::as_str)),
        );
        self.step(&format!("Expanded {column}"), |last| {
            format!(
                "Table.ExpandRecordColumn({last}, {}, {from}, {to})",
                m_literal(&column)
            )
        });
        self.columns
            .extend(names.into_iter().zip(fields.into_iter().map(|(_, v)| v)));
    }

    /// Expands the columns of records, theirs too, and removes those of lists, which no column holds.
    fn finish(mut self) -> (Vec<(String, String)>, Vec<String>) {
        let nested = |v: &&Value| !matches!(v, Value::Null) && is_nested(v);
        let mut i = 0;
        let mut kept = 0usize;
        while let Some((name, values)) = self.columns.get(i) {
            if values.iter().any(nested) {
                let records = values.iter().all(|v| matches!(v, Value::Null | Value::Record(_)));
                let fields = record_fields(values.iter().copied()).0;
                if records
                    && !fields.is_empty()
                    && fields.len() <= MAX_NESTED_FIELDS
                    && self.columns.len().saturating_add(fields.len()) <= MAX_EXPANDED
                {
                    self.expand(i, fields, false);
                } else {
                    self.left_out.push(name.clone());
                }
            } else {
                // an expanded column is empty here
                kept += usize::from(!values.is_empty());
            }
            i += 1;
        }
        // nothing else to load: the item says why it does not
        if kept == 0 || self.left_out.is_empty() {
            return (self.steps, Vec::new());
        }
        let names = text_list(self.left_out.iter().map(String::as_str));
        self.step("Removed Nested Columns", |last| {
            format!("Table.RemoveColumns({last}, {names})")
        });
        (self.steps, self.left_out)
    }
}

fn is_nested(v: &Value) -> bool {
    matches!(v, Value::Record(_) | Value::List(_) | Value::Table(_))
}

const TO_TABLE: &str = "#\"Converted to Table\"";

/// `steps`, then those turning the JSON list `from` into a table, and the columns they leave out:
/// records become rows, a field some of them lack a null there; lists of one length become rows too,
/// under the names of `headers` when it has as many; other values one column.
fn list_table(
    mut steps: Vec<(String, String)>,
    list: &[Value],
    from: &str,
    headers: Option<(&str, &[Value])>,
) -> (Vec<(String, String)>, Vec<String>) {
    if !list.is_empty() && list.iter().all(|v| matches!(v, Value::Record(_))) {
        let (fields, same) = record_fields(list);
        let names = text_list(fields.iter().map(|(n, _)| *n));
        let call = if same {
            format!("Table.FromRecords({from})")
        } else {
            format!("Table.FromRecords({from}, {names}, MissingField.UseNull)")
        };
        steps.push((TO_TABLE.into(), call));
        let names: Vec<String> = fields.iter().map(|(n, _)| n.to_string()).collect();
        rename_step(&mut steps, &names);
        let mut table = Expand::rows(steps, fields);
        for (from, to) in same_but_case(&names) {
            let column = table.columns.iter_mut().find(|(n, _)| *n == from);
            column.into_iter().for_each(|(n, _)| n.clone_from(&to));
        }
        return table.finish();
    }
    let width = |v: &Value| match v {
        Value::List(l) => Some(l.len()).filter(|n| *n > 0),
        _ => None,
    };
    let call = if let Some(n) = list.first().and_then(width)
        && list.iter().all(|v| width(v) == Some(n))
    {
        match headers.filter(|(_, h)| h.len() == n && column_names(h)) {
            Some((h, _)) => format!("Table.FromRows({from}, {h})"),
            None => format!("Table.FromRows({from})"),
        }
    } else {
        format!("Table.FromList({from}, Splitter.SplitByNothing(), {{\"Value\"}})")
    };
    steps.push((TO_TABLE.into(), call));
    (steps, Vec::new())
}

/// Whether `values` can name the columns of a table: texts, no two alike.
fn column_names(values: &[Value]) -> bool {
    let mut seen = HashSet::new();
    values
        .iter()
        .all(|v| matches!(v, Value::Text(t) if !t.trim().is_empty() && seen.insert(t.to_lowercase())))
}

/// The steps of an item that loads, and the columns they leave out.
type Loading = (Vec<(String, String)>, Vec<String>);

/// `steps`, then those turning a JSON record into a table of a row per field, and the columns they
/// leave out; the fields of a record of records of one shape (`{"FR": {…}, "DE": {…}}`) are columns.
/// `None`: it holds lists and records only.
fn record_table(mut steps: Vec<(String, String)>, values: &[Value], from: &str) -> Option<Loading> {
    steps.push((TO_TABLE.into(), format!("Record.ToTable({from})")));
    if !keyed_records(values) {
        // a column holds neither the lists nor the records, which are items of their own
        let nested = values.iter().filter(|v| is_nested(v)).count();
        if nested > 0 {
            steps.push((
                "#\"Filtered Rows\"".into(),
                format!("Table.SelectRows({TO_TABLE}, each not ([Value] is list or [Value] is record))"),
            ));
        }
        return (nested == 0 || nested < values.len()).then_some((steps, Vec::new()));
    }
    // the names are a column of texts
    let key = Value::Text("key".into());
    let columns = vec![("Name", vec![&key]), ("Value", values.iter().collect())];
    let mut table = Expand::rows(steps, columns);
    table.expand(1, record_fields(values).0, true);
    Some(table.finish())
}

/// Whether the values of a record are records of one shape: two at least, each with most of the
/// fields found in any.
fn keyed_records(values: &[Value]) -> bool {
    if values.len() < 2 || !values.iter().all(|v| matches!(v, Value::Record(_))) {
        return false;
    }
    let (fields, _) = record_fields(values);
    !fields.is_empty()
        && fields.len() <= MAX_EXPANDED
        && values
            .iter()
            .all(|v| matches!(v, Value::Record(r) if r.names.len().saturating_mul(2) > fields.len()))
}

/// Most records of a record of records also listed one by one.
const MAX_KEYED_ITEMS: usize = 20;

/// The item of a file of JSON records one per line; `None`: it is not one.
fn json_lines(binary: &str, name: String, opts: &SourceOptions) -> Result<Option<Draft>, Error> {
    let steps = vec![
        (
            "Source".to_string(),
            format!("Table.FromColumns({{Lines.FromBinary({binary}, null, null, 65001)}})"),
        ),
        (
            "#\"Parsed JSON\"".to_string(),
            "Table.TransformColumns(Source, {\"Column1\", Json.Document})".to_string(),
        ),
    ];
    let mut read = steps.clone();
    read.push(("Rows".to_string(), "#\"Parsed JSON\"[Column1]".to_string()));
    let (_, v) = value_of(&let_text(&read, "Rows"), opts)?;
    let Value::List(rows) = v else { return Ok(None) };
    if rows.is_empty() || !rows.iter().all(|v| matches!(v, Value::Record(_))) {
        return Ok(None);
    }
    let mut table = Expand::rows(steps, vec![("Column1", rows.iter().collect())]);
    table.expand(0, record_fields(rows.iter()).0, true);
    let (steps, left_out) = table.finish();
    Ok(Some(Draft {
        name,
        kind: "List",
        steps,
        hidden: false,
        left_out,
        skipped: None,
        cut: None,
    }))
}

fn json(path: &str, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    json_or_lines(&contents(path), stem(path), opts)
}

fn json_or_lines(binary: &str, name: String, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    json_drafts(binary, name.clone(), opts).or_else(|e| {
        // a record per line is no JSON document
        match json_lines(binary, name, opts) {
            Ok(Some(item)) => Ok(vec![item]),
            _ => Err(e),
        }
    })
}

/// Records inside records whose lists are listed.
const MAX_DEPTH: usize = 6;

/// Adds an item for each list and record that the record `r` holds, those of its records too; `r` is the
/// step `from` of `steps`, `path` its name in the document.
fn record_items(
    (steps, from, path): (Vec<(String, String)>, &str, &str),
    r: &Record,
    depth: usize,
    out: &mut Vec<Draft>,
) {
    // `{"columns": ["a", "b"], "data": [[1, 2], …]}`: the one list of names beside the rows
    let mut lists = r.names.iter().zip(&r.values).filter_map(|(n, v)| match v {
        Value::List(l) if !l.is_empty() && column_names(l) => Some((n, l)),
        _ => None,
    });
    let names = lists.next().filter(|_| lists.next().is_none());
    let names = names.map(|(n, l)| (format!("{from}[{}]", m_field(n)), l));
    let headers = names.as_ref().map(|(n, l)| (n.as_str(), l.as_slice()));
    for (field, value) in r.names.iter().zip(&r.values) {
        if out.len() >= MAX_ITEMS {
            return;
        }
        // a field may be named `Source` too
        let step = unique_step(&steps, field);
        let mut steps = steps.clone();
        steps.push((step.clone(), format!("{from}[{}]", m_field(field))));
        let name = if path.is_empty() {
            field.to_string()
        } else {
            format!("{path}.{field}")
        };
        let (kind, made) = match value {
            Value::List(list) => ("List", Some(list_table(steps.clone(), list, &step, headers))),
            Value::Record(inner) => ("Record", record_table(steps.clone(), &inner.values, &step)),
            _ => continue,
        };
        if let Some((steps, left_out)) = made {
            out.push(Draft {
                name: name.clone(),
                kind,
                steps,
                hidden: false,
                left_out,
                skipped: None,
                cut: None,
            });
        }
        if let Value::Record(inner) = value
            && depth < MAX_DEPTH
            && !keyed_records(&inner.values)
        {
            record_items((steps, &step, &name), inner, depth + 1, out);
        }
    }
}

/// The items of a JSON document read by `Json.Document(binary)`.
fn json_drafts(binary: &str, name: String, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    let source = format!("Json.Document({binary})");
    let (_, v) = value_of(&source, opts)?;
    let base = ("Source".to_string(), source);
    let mut out = Vec::new();
    match v {
        Value::List(list) => {
            let (steps, left_out) = list_table(vec![base], &list, "Source", None);
            out.push(Draft {
                name,
                kind: "List",
                steps,
                hidden: false,
                left_out,
                skipped: None,
                cut: None,
            });
        }
        Value::Record(r) => {
            if let Some((steps, left_out)) = record_table(vec![base.clone()], &r.values, "Source") {
                out.push(Draft {
                    name,
                    kind: "Record",
                    steps,
                    hidden: false,
                    left_out,
                    skipped: None,
                    cut: None,
                });
            }
            if r.values.len() > MAX_KEYED_ITEMS && keyed_records(&r.values) {
                return Ok(out);
            }
            record_items((vec![base], "Source", ""), &r, 0, &mut out);
        }
        _ => {
            return Err(Error::UnsupportedSource(
                "the JSON file holds a single value, not a list or a record".into(),
            ));
        }
    }
    Ok(out)
}

/// The tables of an XML document (docs/formats/data-sources.md, *Navigator*): `Xml.Tables` of
/// the file, then one item per element path that holds a table: the root element's (named after
/// it), then each child element name whose cells hold tables, named `root/child/…`, its tables
/// appended (`Table.Combine(List.Select(parent[child], each _ is table))`). Columns that hold
/// nested tables are removed from an item, so each loads; an element path with no other column
/// is not listed. The step names are BIcraft's own.
fn xml(path: &str, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    let head = head_bytes(path, opts).unwrap_or_default();
    xml_drafts(&contents(path), &head, stem(path), opts)
}

/// [`xml`] of the document `binary`, which starts with `head`.
fn xml_drafts(binary: &str, head: &[u8], name: String, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    let source = format!("Xml.Tables({binary})");
    let (_, v) = value_of(&source, opts)?;
    let Value::Table(root) = v else {
        return Err(Error::UnsupportedSource(
            "the XML document did not read as a table".into(),
        ));
    };
    let name = xml_root_name(head).unwrap_or(name);
    let mut out = Vec::new();
    xml_items(&[&root], name, vec![("Source".to_string(), source)], &mut out, 0);
    Ok(out)
}

/// The local name of a document's root element, read from the start of its bytes (`None` when
/// it is not there, e.g. a UTF-16 document).
fn xml_root_name(head: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(head)).into_owned();
    let mut lex = super::xml::Lexer::piece(&text, false);
    while let Some(tok) = lex.next_tok() {
        if let super::xml::Tok::Start(name, _, _) = tok {
            return (!name.is_empty()).then(|| name.to_string());
        }
    }
    None
}

/// The items of the tables at one element path (`tables`, appended by the item's `steps`) and of
/// the element paths under it, depth first.
fn xml_items(
    tables: &[&Table],
    name: String,
    steps: Vec<(String, String)>,
    out: &mut Vec<Draft>,
    depth: usize,
) {
    if depth >= super::lib::xmldoc::MAX_DEPTH || out.len() >= MAX_ITEMS {
        return;
    }
    // the appended columns, in order of first appearance; nested: one of its cells is a table
    let mut columns: Vec<(Rc<str>, bool)> = Vec::new();
    let mut at: HashMap<Rc<str>, usize> = HashMap::new();
    for t in tables {
        for (i, c) in t.columns.iter().enumerate() {
            let nested = t.rows.iter().any(|r| matches!(r.get(i), Some(Value::Table(_))));
            match at.get(&c.name).and_then(|&k| columns.get_mut(k)) {
                Some(e) => e.1 |= nested,
                None => {
                    at.insert(c.name.clone(), columns.len());
                    columns.push((c.name.clone(), nested));
                }
            }
        }
    }
    let last = steps.last().map(|(n, _)| n.clone()).unwrap_or_default();
    let nested: Vec<&str> = columns.iter().filter(|(_, n)| *n).map(|(c, _)| &**c).collect();
    if columns.len() > nested.len() {
        let mut item = steps.clone();
        if !nested.is_empty() {
            let list: Vec<String> = nested.iter().map(|c| m_literal(c)).collect();
            item.push((
                "#\"Removed Nested Tables\"".into(),
                format!("Table.RemoveColumns({last},{{{}}})", list.join(", ")),
            ));
        }
        out.push(Draft {
            name: name.clone(),
            kind: "Table",
            steps: item,
            hidden: false,
            left_out: Vec::new(),
            skipped: None,
            cut: None,
        });
    }
    for col in nested {
        if out.len() >= MAX_ITEMS {
            return;
        }
        let children: Vec<&Table> = tables
            .iter()
            .flat_map(|t| {
                let i = t.index(col);
                t.rows.iter().filter_map(move |r| match i.and_then(|i| r.get(i)) {
                    Some(Value::Table(x)) => Some(&**x),
                    _ => None,
                })
            })
            .collect();
        let mut next = steps.clone();
        next.push((
            unique_step(&steps, col),
            format!(
                "Table.Combine(List.Select({last}[{}], each _ is table))",
                m_field(col)
            ),
        ));
        xml_items(&children, format!("{name}/{col}"), next, out, depth + 1);
    }
}

/// A step name for `name` that no step of `steps` (nor the head step of [`finish`]) has.
fn unique_step(steps: &[(String, String)], name: &str) -> String {
    let taken = |s: &str| s == "__bicraft_head" || steps.iter().any(|(n, _)| n == s);
    let first = m_field(name);
    if !taken(&first) {
        return first;
    }
    (2..=steps.len().saturating_add(2))
        .map(|n| m_field(&format!("{name} ({n})")))
        .find(|s| !taken(s))
        .unwrap_or(first)
}

/// The columns of a folder's file list that load (its `Content` and `Attributes` do not).
pub const FOLDER_COLUMNS: &str =
    "{\"Name\", \"Extension\", \"Date accessed\", \"Date modified\", \"Date created\", \"Folder Path\"}";

fn folder(path: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Listed, Error> {
    let source = format!("Folder.Files({})", m_literal(path));
    let name = Path::new(path.trim_end_matches(['/', '\\']))
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Folder")
        .to_string();
    folder_items(source, name, opts, nav)
}

/// The items of a file list: its own ([`folder_drafts`]), then those of the ZIP archives in it.
fn folder_items(
    source: String,
    name: String,
    opts: &SourceOptions,
    nav: &NavOptions,
) -> Result<Listed, Error> {
    let title = format!("{name} archives");
    let (drafts, archives) = folder_drafts(source.clone(), name, opts, nav)?;
    let mut out = finished(drafts, opts, nav);
    out.append(archive::of_folder(&source, &title, &archives, (opts, nav)));
    out.truncate(MAX_ITEMS);
    Ok(out)
}

/// The items of a file list (`Folder.Files`, `SharePoint.Files`): the list's loadable columns,
/// and its CSV files appended, read as the first one is; and its ZIP archives, each by its folder, its name
/// and its content.
fn folder_drafts(
    source: String,
    name: String,
    opts: &SourceOptions,
    nav: &NavOptions,
) -> Result<(Vec<Draft>, Vec<archive::InFolder>), Error> {
    let (mut interp, v) = value_of(&source, opts)?;
    let v = match v {
        Value::Remote(r) => match super::remote::force(&mut interp, &r) {
            Ok(t) => Value::Table(t),
            Err(Flow::Fatal(e)) => return Err(e),
            Err(Flow::Err(e)) => {
                return Err(Error::Evaluation {
                    reason: e.reason.clone(),
                    message: e.told(),
                });
            }
        },
        v => v,
    };
    let Value::Table(t) = v else {
        return Err(Error::UnsupportedSource(
            "the folder did not list its files".into(),
        ));
    };
    let base = ("Source".to_string(), source);
    let mut out = vec![Draft {
        name: name.clone(),
        kind: "Folder",
        steps: vec![
            base.clone(),
            (
                "#\"Removed Other Columns\"".into(),
                format!("Table.SelectColumns(Source,{FOLDER_COLUMNS})"),
            ),
        ],
        hidden: false,
        left_out: Vec::new(),
        skipped: None,
        cut: None,
    }];
    // the text files appended, read as the first one is
    let (Some(ce), Some(cc)) = (t.index("Extension"), t.index("Content")) else {
        return Ok((out, Vec::new()));
    };
    let is = |r: &[Value], extension: &str| {
        r.get(ce)
            .and_then(text_of)
            .is_some_and(|e| e.eq_ignore_ascii_case(extension))
    };
    let mut archives = Vec::new();
    if let (Some(cn), Some(cf)) = (t.index("Name"), t.index("Folder Path")) {
        for r in t.rows.iter().filter(|r| is(r, ".zip")).take(MAX_ITEMS) {
            let text = |c: usize| r.get(c).and_then(text_of);
            if let (Some(folder), Some(name), Some(content)) = (text(cf), text(cn), r.get(cc)) {
                let content = content.clone();
                archives.push(archive::InFolder {
                    folder,
                    name,
                    content,
                });
            }
        }
    }
    let first = t.rows.iter().find(|r| is(r, ".csv"));
    if let Some(row) = first
        && let Some(content) = row.get(cc)
    {
        let head = bytes_head(content, SNIFF_BYTES)?;
        let (code_page, text, delimiter) = sniffed(&head, false, nav.culture(opts), nav);
        let start = textforms::start(&text, delimiter);
        let mut doc = format!(
            "Csv.Document(_, {})",
            csv_options(delimiter, start.columns, code_page)
        );
        if start.skip > 0 {
            doc = format!("Table.Skip({doc}, {})", start.skip);
        }
        let each = if csv_header(after_lines(&text, start.skip), delimiter).is_some() {
            format!("Table.PromoteHeaders({doc}, [PromoteAllScalars=true])")
        } else {
            doc
        };
        out.push(Draft {
            name: format!("{name} (combined)"),
            kind: "Combined",
            steps: vec![
                base,
                (
                    "#\"Filtered Rows\"".into(),
                    "Table.SelectRows(Source, each Text.Lower([Extension]) = \".csv\")".into(),
                ),
                (
                    "#\"Combined Files\"".into(),
                    format!("Table.Combine(List.Transform(#\"Filtered Rows\"[Content], each {each}))"),
                ),
            ],
            hidden: false,
            left_out: Vec::new(),
            skipped: None,
            cut: None,
        });
    }
    Ok((out, archives))
}

/// The source call of a SQL Server database: `Sql.Database(server, database[, [Query = …]])`.
pub fn sql_source(server: &str, database: &str, query: Option<&str>) -> String {
    match query {
        Some(q) => format!(
            "Sql.Database({}, {}, [Query={}])",
            m_literal(server),
            m_literal(database),
            m_literal(q)
        ),
        None => format!("Sql.Database({}, {})", m_literal(server), m_literal(database)),
    }
}

/// The Navigator of a SQL Server database (docs/formats/tds.md, *Navigation*): its user tables and
/// views, each with a navigation query (`Source = Sql.Database(server, database)`,
/// then the `{[Schema = …, Item = …]}[Data]` step named `schema_item`); with a native `query`, one
/// item `Query1` whose query is the source call itself. The listing runs through the connector
/// `opts.connectors` holds (it must handle `Sql.Database`); nothing is previewed here.
pub fn sql_server(
    server: &str,
    database: &str,
    query: Option<&str>,
    opts: &SourceOptions,
) -> Result<Vec<NavItem>, Error> {
    database_items(sql_source(server, database, query), query.is_some(), opts)
}

/// The source call of a PostgreSQL database: `PostgreSQL.Database(server, database[, [Query =
/// …]])`.
pub fn postgres_source(server: &str, database: &str, query: Option<&str>) -> String {
    match query {
        Some(q) => format!(
            "PostgreSQL.Database({}, {}, [Query={}])",
            m_literal(server),
            m_literal(database),
            m_literal(q)
        ),
        None => format!(
            "PostgreSQL.Database({}, {})",
            m_literal(server),
            m_literal(database)
        ),
    }
}

/// The Navigator of a PostgreSQL database (docs/formats/data-sources.md, *PostgreSQL*): as
/// [`sql_server`]'s, over `PostgreSQL.Database`. The listing runs through the connector
/// `opts.connectors` holds (it must handle `PostgreSQL.Database`).
pub fn postgresql(
    server: &str,
    database: &str,
    query: Option<&str>,
    opts: &SourceOptions,
) -> Result<Vec<NavItem>, Error> {
    database_items(postgres_source(server, database, query), query.is_some(), opts)
}

/// The source call of a MySQL database: `MySQL.Database(server, database[, [Query = …]])`.
pub fn mysql_source(server: &str, database: &str, query: Option<&str>) -> String {
    match query {
        Some(q) => format!(
            "MySQL.Database({}, {}, [Query={}])",
            m_literal(server),
            m_literal(database),
            m_literal(q)
        ),
        None => format!("MySQL.Database({}, {})", m_literal(server), m_literal(database)),
    }
}

/// The Navigator of an Azure Database for PostgreSQL server: as [`postgresql`]'s, over
/// `AzurePostgreSQL.Database(server, database)`, the function Power Query's Azure Database for
/// PostgreSQL connector takes (Microsoft Learn); it takes no native query here.
pub fn azure_postgresql(server: &str, database: &str, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    let source = format!(
        "AzurePostgreSQL.Database({}, {})",
        m_literal(server),
        m_literal(database)
    );
    database_items(source, false, opts)
}

/// The Navigator of an Azure HorizonDB database: as [`postgresql`]'s, over
/// `AzureHorizonDB.Database(server, database)`, the function Power Query's Azure HorizonDB
/// Database connector takes (Microsoft Learn); it takes no native query.
pub fn azure_horizondb(server: &str, database: &str, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    let source = format!(
        "AzureHorizonDB.Database({}, {})",
        m_literal(server),
        m_literal(database)
    );
    database_items(source, false, opts)
}

/// The Navigator of an Azure Database for MySQL server: as [`mysql`]'s, over
/// `AzureDatabaseForMySQL.Database(server, database)`, the function Power Query's Azure Database
/// for MySQL connector takes (Microsoft Learn); it takes no native query here.
pub fn azure_mysql(server: &str, database: &str, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    let source = format!(
        "AzureDatabaseForMySQL.Database({}, {})",
        m_literal(server),
        m_literal(database)
    );
    database_items(source, false, opts)
}

/// The source call of a Power BI datamart's TDS endpoint: `PowerBI.Datamarts(server)`
/// (docs/formats/fabric.md, *Power BI datamarts*).
pub fn datamarts_source(server: &str) -> String {
    format!("PowerBI.Datamarts({})", m_literal(server))
}

/// The Navigator of a Power BI datamart's TDS endpoint (docs/formats/fabric.md, *Power BI
/// datamarts*): the tables and views of each database the endpoint lists, named
/// `database.table`, each with the query `Source = PowerBI.Datamarts(server)`, then the
/// `{[Name=…,Kind="Database"]}[Data]` and `{[Name=…,Kind="Table"]}[Data]` steps. The listings run
/// through the connector `opts.connectors` holds (it must handle `PowerBI.Datamarts`); the flag
/// says the listing stopped at [`MAX_ITEMS`] items or [`MAX_LISTINGS`] listings.
pub fn datamarts(server: &str, opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    level_items(datamarts_source(server), "Database", opts)
}

/// The Navigator of a Dataverse environment (docs/formats/tds.md, *Dataverse*): as
/// [`sql_server`]'s, over `CommonDataService.Database(server)`, the function Power Query's
/// Dataverse connector takes (Microsoft Learn): the environment's tables, in schema `dbo` and so
/// named by their logical name alone. The SQL Server connector runs it; it takes no native query
/// here (`Value.NativeQuery` over the source runs one).
pub fn dataverse(server: &str, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    let source = format!("CommonDataService.Database({})", m_literal(server));
    database_items(source, false, opts)
}

/// The source of a SQL database in Fabric (docs/formats/fabric.md): `FabricSql.Contents()`
/// navigated to the workspace and the database by their REST API ids.
pub fn fabric_sql_source(workspace: &str, database: &str) -> String {
    format!(
        "FabricSql.Contents(){{[workspaceId={}]}}[Data]{{[sqlDatabaseId={}]}}[Data]",
        m_literal(workspace),
        m_literal(database)
    )
}

/// The Navigator of a SQL database in Fabric, as [`sql_server`]'s over [`fabric_sql_source`]. The
/// listing runs through the connector `opts.connectors` holds (it must handle
/// `FabricSql.Contents`).
pub fn fabric_sql(workspace: &str, database: &str, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    database_items(fabric_sql_source(workspace, database), false, opts)
}

/// A kind of item of a Fabric workspace whose tables Get data lists (docs/formats/fabric.md, *Navigation*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FabricItem {
    Warehouse,
    Lakehouse,
}

impl FabricItem {
    /// The connector's function, and the column of an item's id.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            FabricItem::Warehouse => ("Fabric.Warehouse", "warehouseId"),
            FabricItem::Lakehouse => ("Lakehouse.Contents", "lakehouseId"),
        }
    }
}

/// The items of the workspace `workspace` (its id), or without it the workspaces, that the signed-in account
/// reaches: (name, id, kind) each. The listing runs through the connector `opts.connectors` holds.
pub fn fabric_level(
    of: FabricItem,
    workspace: Option<&str>,
    opts: &SourceOptions,
) -> Result<Vec<(String, String, String)>, Error> {
    let (function, item) = of.names();
    let (source, id) = match workspace {
        None => (format!("{function}()"), "workspaceId"),
        Some(w) => (
            format!("{function}(){{[workspaceId={}]}}[Data]", m_literal(w)),
            item,
        ),
    };
    let t = super::load_m_with(
        &format!("Table.SelectColumns({source}, {{\"Name\", \"{id}\", \"Kind\"}})"),
        opts,
    )?;
    let text = |name: &str, i: usize| match t.column(name).and_then(|c| c.values.get(i)) {
        Some(crate::CellValue::Text(s)) => s.clone(),
        _ => String::new(),
    };
    let rows = 0..t.row_count().min(MAX_ITEMS);
    Ok(rows
        .map(|i| (text("Name", i), text(id, i), text("Kind", i)))
        .collect())
}

/// The Navigator of a warehouse or a lakehouse of Fabric, the workspace and the item by their REST API ids: its
/// tables and views, as [`sql_server`]'s.
pub fn fabric_tables(
    of: FabricItem,
    workspace: &str,
    item: &str,
    opts: &SourceOptions,
) -> Result<Vec<NavItem>, Error> {
    let (function, id) = of.names();
    let source = format!(
        "{function}(){{[workspaceId={}]}}[Data]{{[{id}={}]}}[Data]",
        m_literal(workspace),
        m_literal(item)
    );
    database_items(source, false, opts)
}

/// The Navigator of a Fabric item's SQL analytics endpoint, as [`sql_server`]'s over
/// `OneLake.SqlAnalytics(workspace, database, artifactType)` (the workspace id, the item's name
/// and type). The listing runs through the connector `opts.connectors` holds.
pub fn fabric_sql_analytics(
    workspace: &str,
    database: &str,
    artifact_type: &str,
    opts: &SourceOptions,
) -> Result<Vec<NavItem>, Error> {
    let source = format!(
        "OneLake.SqlAnalytics({}, {}, {})",
        m_literal(workspace),
        m_literal(database),
        m_literal(artifact_type)
    );
    database_items(source, false, opts)
}

/// The source of a database of an Azure Synapse Analytics workspace's SQL pool
/// (docs/formats/synapse-workspace.md): `Synapse.Contents()` navigated by `Name` to the
/// workspace, the pool (`Built-in` for the serverless one) and the database (a dedicated pool's
/// is named after it), BIcraft's own keys (Learn gives no sample).
pub fn synapse_source(workspace: &str, pool: &str, database: &str) -> String {
    format!(
        "Synapse.Contents(){{[Name={}]}}[Data]{{[Name={}]}}[Data]{{[Name={}]}}[Data]",
        m_literal(workspace),
        m_literal(pool),
        m_literal(database)
    )
}

/// The Navigator of a database of an Azure Synapse Analytics workspace's SQL pool, as
/// [`sql_server`]'s over [`synapse_source`]. The listing runs through the connector
/// `opts.connectors` holds (it must handle `Synapse.Contents`).
pub fn synapse(
    workspace: &str,
    pool: &str,
    database: &str,
    opts: &SourceOptions,
) -> Result<Vec<NavItem>, Error> {
    database_items(synapse_source(workspace, pool, database), false, opts)
}

/// One entry of a level of `Synapse.Contents()` above a database's tables: a workspace, a SQL
/// pool or a database ([`synapse_level`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SynapseEntry {
    pub name: String,
    /// `Workspace`, `ServerlessSqlPool`, `DedicatedSqlPool` or `Database`.
    pub kind: String,
    /// A pool's REST status (`Online`, `Paused`…); empty for the other entries and `Built-in`.
    pub status: String,
}

/// The entries of `Synapse.Contents()` navigated by `Name` down `path` (none: the workspaces;
/// a workspace: its pools; a workspace and a pool: the pool's databases), as the connector
/// `opts.connectors` holds lists them (docs/formats/synapse-workspace.md, *Navigation*). At most
/// [`MAX_ITEMS`] entries; the paths deeper than a pool are a database's tables ([`synapse`]).
pub fn synapse_level(path: &[&str], opts: &SourceOptions) -> Result<Vec<SynapseEntry>, Error> {
    let mut expr = "Synapse.Contents()".to_string();
    for name in path.iter().take(2) {
        expr.push_str(&format!("{{[Name={}]}}[Data]", m_literal(name)));
    }
    let t = super::load_m_with(&format!("Table.RemoveColumns({expr}, {{\"Data\"}})"), opts)?;
    let text = |name: &str, i: usize| -> String {
        match t.column(name).and_then(|c| c.values.get(i)) {
            Some(crate::CellValue::Text(s)) => s.clone(),
            _ => String::new(),
        }
    };
    Ok((0..t.row_count().min(MAX_ITEMS))
        .map(|i| SynapseEntry {
            name: text("Name", i),
            kind: text("Kind", i),
            status: text("Status", i),
        })
        .collect())
}

/// The source call of an Amazon Redshift database: `AmazonRedshift.Database(server, database,
/// [Implementation="2.0"])`, as Power Query's Amazon Redshift connector writes it (Microsoft
/// Learn).
pub fn amazon_redshift_source(server: &str, database: &str) -> String {
    format!(
        "AmazonRedshift.Database({}, {}, [Implementation=\"2.0\"])",
        m_literal(server),
        m_literal(database)
    )
}

/// The Navigator of an Amazon Redshift database (docs/formats/data-sources.md, *Amazon
/// Redshift*): the tables and views of each schema, named `schema.table`, each with the
/// navigation query of Learn's sample (`Source = AmazonRedshift.Database(…)`, then a step named
/// by the schema, `Source{[Name = schema]}[Data]`, and one named by the table with `1`
/// appended, `schema{[Name = table]}[Data]`). The listings (the schemas, then one per schema, at
/// most [`MAX_LISTINGS`]) run through the connector `opts.connectors` holds (it must handle
/// `AmazonRedshift.Database`); the flag says the listing stopped at [`MAX_ITEMS`] items or
/// [`MAX_LISTINGS`] listings.
pub fn amazon_redshift(
    server: &str,
    database: &str,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    let source = amazon_redshift_source(server, database);
    let schemas = nav_rows(&source, opts)?;
    let mut out = Vec::new();
    for (i, (schema, _)) in schemas.iter().filter(|(_, k)| k == "Schema").enumerate() {
        // the schemas' listing was the first
        if i + 1 >= MAX_LISTINGS {
            return Ok((out, true));
        }
        let schema_step = match m_field(schema) {
            s if s == "Source" => m_field(&format!("{schema}_Schema")),
            s => s,
        };
        let tables = nav_rows(&format!("{source}{{[Name={}]}}[Data]", m_literal(schema)), opts)?;
        for (table, kind) in tables {
            if kind != "Table" && kind != "View" {
                continue;
            }
            if out.len() >= MAX_ITEMS {
                return Ok((out, true));
            }
            let mut leaf = format!("{table}1");
            while m_field(&leaf) == schema_step || leaf == "Source" {
                leaf.push('1');
            }
            let table_step = m_field(&leaf);
            let steps = vec![
                ("Source".to_string(), source.clone()),
                (
                    schema_step.clone(),
                    format!("Source{{[Name={}]}}[Data]", m_literal(schema)),
                ),
                (
                    table_step.clone(),
                    format!("{schema_step}{{[Name={}]}}[Data]", m_literal(&table)),
                ),
            ];
            out.push(NavItem {
                name: format!("{schema}.{table}"),
                kind,
                m: let_text(&steps, &table_step),
                hidden: false,
                error: None,
            });
        }
    }
    Ok((out, false))
}

/// The Navigator of a MySQL database (docs/formats/data-sources.md, *MySQL*): as
/// [`sql_server`]'s, over `MySQL.Database` (`Schema` is the database of each table). The listing
/// runs through the connector `opts.connectors` holds (it must handle `MySQL.Database`).
pub fn mysql(
    server: &str,
    database: &str,
    query: Option<&str>,
    opts: &SourceOptions,
) -> Result<Vec<NavItem>, Error> {
    database_items(mysql_source(server, database, query), query.is_some(), opts)
}

/// The source call of an IBM Db2 database: `DB2.Database(server, database[, [Query = …]])`.
pub fn db2_source(server: &str, database: &str, query: Option<&str>) -> String {
    match query {
        Some(q) => format!(
            "DB2.Database({}, {}, [Query={}])",
            m_literal(server),
            m_literal(database),
            m_literal(q)
        ),
        None => format!("DB2.Database({}, {})", m_literal(server), m_literal(database)),
    }
}

/// The Navigator of an IBM Db2 database (docs/formats/db2.md): as [`sql_server`]'s, over
/// `DB2.Database`. The listing runs through the connector `opts.connectors` holds (it must
/// handle `DB2.Database`).
pub fn db2(
    server: &str,
    database: &str,
    query: Option<&str>,
    opts: &SourceOptions,
) -> Result<Vec<NavItem>, Error> {
    database_items(db2_source(server, database, query), query.is_some(), opts)
}

/// The source call of an IBM Informix database: `Informix.Database(server, database[, [Query =
/// …]])`.
pub fn informix_source(server: &str, database: &str, query: Option<&str>) -> String {
    match query {
        Some(q) => format!(
            "Informix.Database({}, {}, [Query={}])",
            m_literal(server),
            m_literal(database),
            m_literal(q)
        ),
        None => format!(
            "Informix.Database({}, {})",
            m_literal(server),
            m_literal(database)
        ),
    }
}

/// The Navigator of an IBM Informix database (docs/formats/db2.md, *IBM Informix*): as [`db2`]'s,
/// over `Informix.Database`. The listing runs through the connector `opts.connectors` holds (it
/// must handle `Informix.Database`).
pub fn informix(
    server: &str,
    database: &str,
    query: Option<&str>,
    opts: &SourceOptions,
) -> Result<Vec<NavItem>, Error> {
    database_items(informix_source(server, database, query), query.is_some(), opts)
}

/// The source call of an SAP HANA server: `SapHana.Database(server, [Implementation = "2.0"[,
/// Query = …]])`, the options Microsoft Learn's examples write.
pub fn hana_source(server: &str, query: Option<&str>) -> String {
    match query {
        Some(q) => format!(
            "SapHana.Database({}, [Query={}, Implementation=\"2.0\"])",
            m_literal(server),
            m_literal(q)
        ),
        None => format!(
            "SapHana.Database({}, [Implementation=\"2.0\"])",
            m_literal(server)
        ),
    }
}

/// The Navigator of an SAP HANA server (docs/formats/hana.md): as [`sql_server`]'s, over
/// `SapHana.Database`: the tables and views outside SAP HANA's own schemas. The listing runs
/// through the connector `opts.connectors` holds (it must handle `SapHana.Database`).
pub fn hana(server: &str, query: Option<&str>, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    database_items(hana_source(server, query), query.is_some(), opts)
}

/// The source call of an Oracle server: `Oracle.Database(server)`, the function of Power Query's
/// Oracle database connector (Microsoft Learn), with `[Query=…]` for a native statement.
pub fn oracle_source(server: &str, query: Option<&str>) -> String {
    match query {
        Some(q) => format!("Oracle.Database({}, [Query={}])", m_literal(server), m_literal(q)),
        None => format!("Oracle.Database({})", m_literal(server)),
    }
}

/// The Navigator of an Oracle server (docs/formats/oracle.md): as [`hana`]'s, over
/// `Oracle.Database`: the tables and views outside the schemas Oracle maintains. The listing runs
/// through the connector `opts.connectors` holds (it must handle `Oracle.Database`).
pub fn oracle(server: &str, query: Option<&str>, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    database_items(oracle_source(server, query), query.is_some(), opts)
}

/// The source call of a Spark server as Power BI Desktop's Get data writes it
/// (docs/formats/desktop-connectors.md): `ApacheSpark.Tables(server, 0, [BatchSize=null,
/// HierarchicalNavigation=null, Implementation=null])`, the protocol as its number (2 for Thrift
/// over HTTP, `server` then a URL) and every advanced option null, but `HierarchicalNavigation=true`
/// for the Navigator's view by database.
pub fn spark_source(server: &str, http: bool, hierarchical: bool) -> String {
    format!(
        "ApacheSpark.Tables({}, {}, [BatchSize=null, HierarchicalNavigation={}, Implementation=null])",
        m_literal(server),
        if http { 2 } else { 0 },
        if hierarchical { "true" } else { "null" }
    )
}

/// The Navigator of a Spark server (docs/formats/hiveserver2.md): every table and view of the
/// flat list (`Name` `schema.table`, the bare table name in `default`, `Schema`, `Item`), each
/// reached by its `Schema` and `Item`; with `hierarchical`, as Desktop's view by database
/// (docs/formats/desktop-connectors.md), the tables and views of each database named
/// `database.table`, reached through a `<db>_Schema` and a `<table>_Table` (or `_View`) step.
/// The listing runs through the connector `opts.connectors` holds (it must handle
/// `ApacheSpark.Tables`). The flag says the listing stopped at [`MAX_ITEMS`] items or
/// [`MAX_LISTINGS`] listings.
pub fn spark(
    server: &str,
    http: bool,
    hierarchical: bool,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    let source = spark_source(server, http, hierarchical);
    if hierarchical {
        schema_items(source, opts)
    } else {
        database_items(source, false, opts).map(|items| (items, false))
    }
}

/// The source call of an Impala server as Power BI Desktop's Get data writes it
/// (docs/formats/desktop-connectors.md): `Impala.Database(server, [Implementation=null,
/// ConnectionTimeout=null, CommandTimeout=null])`.
pub fn impala_source(server: &str) -> String {
    format!(
        "Impala.Database({}, [Implementation=null, ConnectionTimeout=null, CommandTimeout=null])",
        m_literal(server)
    )
}

/// The Navigator of an Impala server (docs/formats/hiveserver2.md): the tables and views of each
/// database, named `database.table`, each with its navigation query (`Source =
/// Impala.Database(…)`, then `<db>_Schema` and `<table>_Table` (or `_View`) steps: Desktop's
/// Navigator calls a database a `Schema`). The
/// listings run through the connector `opts.connectors` holds (it must handle
/// `Impala.Database`). The flag says the listing stopped at [`MAX_ITEMS`] items or
/// [`MAX_LISTINGS`] listings.
pub fn impala(server: &str, opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    schema_items(impala_source(server), opts)
}

/// The source call of a Hive LLAP database: `ApacheHiveLLAP.Database(server, database,
/// HiveProtocol.Standard | HiveProtocol.HTTP)`, the Thrift transport constants of Desktop's shared
/// environment (1 and 2; docs/formats/hiveserver2.md).
pub fn hive_llap_source(server: &str, database: &str, http: bool) -> String {
    format!(
        "ApacheHiveLLAP.Database({}, {}, HiveProtocol.{})",
        m_literal(server),
        m_literal(database),
        if http { "HTTP" } else { "Standard" }
    )
}

/// The source call of an Azure HDInsight Interactive Query database: `AzureHiveLLAP.Database(server,
/// database)`.
pub fn azure_hive_llap_source(server: &str, database: &str) -> String {
    format!(
        "AzureHiveLLAP.Database({}, {})",
        m_literal(server),
        m_literal(database)
    )
}

/// The Navigator of a Hive LLAP database (docs/formats/hiveserver2.md), the source call
/// [`hive_llap_source`] or [`azure_hive_llap_source`] writes: the tables and views of the
/// call's database, each with a `Source` step and a `<table>_Table` or `_View` step navigated by
/// `Name` and `Kind`. The listing runs through the connector `opts.connectors` holds (it must
/// handle the source's function); the flag says it stopped at [`MAX_ITEMS`] items.
pub fn hive_llap(source: String, opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    let mut out = Vec::new();
    for (table, kind) in nav_rows(&source, opts)? {
        if kind != "Table" && kind != "View" {
            continue;
        }
        if out.len() >= MAX_ITEMS {
            return Ok((out, true));
        }
        let table_step = m_field(&format!("{table}_{kind}"));
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (table_step.clone(), nav_step("Source", &table, &kind)),
        ];
        out.push(NavItem {
            name: table,
            kind,
            m: let_text(&steps, &table_step),
            hidden: false,
            error: None,
        });
    }
    Ok((out, false))
}

/// The Navigator of a SingleStore database (docs/formats/mysql.md, *SingleStore*): its tables and
/// views, each `m` `SingleStoreODBC.Contents(server, database)` (Microsoft Learn's SingleStore
/// connector) then `<table>_<Kind> = Source{[Name, Kind]}[Data]`, the shape of
/// `MariaDB.Contents` with a database (Learn does not describe SingleStore's Navigator). The
/// listing runs through the connector `opts.connectors` holds; the flag says it stopped at
/// [`MAX_ITEMS`] items.
pub fn singlestore(
    server: &str,
    database: &str,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    let source = format!(
        "SingleStoreODBC.Contents({}, {})",
        m_literal(server),
        m_literal(database)
    );
    let mut out = Vec::new();
    for (table, kind) in nav_rows(&source, opts)? {
        if kind != "Table" && kind != "View" {
            continue;
        }
        if out.len() >= MAX_ITEMS {
            return Ok((out, true));
        }
        let step = m_field(&format!("{table}_{kind}"));
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (step.clone(), nav_step("Source", &table, &kind)),
        ];
        out.push(NavItem {
            name: table,
            kind,
            m: let_text(&steps, &step),
            hidden: false,
            error: None,
        });
    }
    Ok((out, false))
}

/// The source call of a MariaDB server: `MariaDB.Contents(server[, database])`, the function of
/// Power Query's MariaDB connector (Microsoft Learn).
pub fn mariadb_source(server: &str, database: Option<&str>) -> String {
    match database {
        Some(d) => format!("MariaDB.Contents({}, {})", m_literal(server), m_literal(d)),
        None => format!("MariaDB.Contents({})", m_literal(server)),
    }
}

/// The Navigator of a MariaDB server (docs/formats/mysql.md, *MariaDB*), navigated by `Name` and
/// `Kind`: with a database (`database`, or `server;database`), its tables and views (`Source`, then a `<table>_Table` or `_View`
/// step); without one, each database's (named `database.table`, with a `<db>_Database` step
/// between). The listings run through the connector `opts.connectors` holds (it must handle
/// `MariaDB.Contents`). The flag says the listing stopped at [`MAX_ITEMS`] items or
/// [`MAX_LISTINGS`] listings.
pub fn mariadb(
    server: &str,
    database: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    let source = mariadb_source(server, database);
    // the server text may name the database itself: `server;database`
    let named = server.split_once(';').is_some_and(|(_, d)| !d.trim().is_empty());
    let databases: Vec<Option<String>> = if database.is_some() || named {
        vec![None]
    } else {
        nav_rows(&source, opts)?
            .into_iter()
            .filter(|(_, k)| k == "Database")
            .map(|(n, _)| Some(n))
            .collect()
    };
    let mut out = Vec::new();
    for (i, db) in databases.iter().enumerate() {
        if i + 1 >= MAX_LISTINGS {
            return Ok((out, true));
        }
        let (of, mut steps) = match db {
            Some(db) => {
                let step = m_field(&format!("{db}_Database"));
                let steps = vec![
                    ("Source".to_string(), source.clone()),
                    (step.clone(), nav_step("Source", db, "Database")),
                ];
                (step, steps)
            }
            None => ("Source".to_string(), vec![("Source".to_string(), source.clone())]),
        };
        let listing = match db {
            Some(db) => nav_step(&source, db, "Database"),
            None => source.clone(),
        };
        for (table, kind) in nav_rows(&listing, opts)? {
            if kind != "Table" && kind != "View" {
                continue;
            }
            if out.len() >= MAX_ITEMS {
                return Ok((out, true));
            }
            let table_step = m_field(&format!("{table}_{kind}"));
            steps.truncate(if db.is_some() { 2 } else { 1 });
            steps.push((table_step.clone(), nav_step(&of, &table, &kind)));
            out.push(NavItem {
                name: match db {
                    Some(db) => format!("{db}.{table}"),
                    None => table,
                },
                kind,
                m: let_text(&steps, &table_step),
                hidden: false,
                error: None,
            });
        }
    }
    Ok((out, false))
}

/// The source call of a Vertica database: `Vertica.Database(server, database)`, the function of
/// Power Query's Vertica connector (Microsoft Learn).
pub fn vertica_source(server: &str, database: &str) -> String {
    format!("Vertica.Database({}, {})", m_literal(server), m_literal(database))
}

/// The Navigator of a Vertica database (docs/formats/vertica.md), navigated by `Name` and `Kind`:
/// the tables and views of each schema, named `schema.table`, each with a `Source` step, a
/// `<schema>_Schema` step and a `<table>_Table` or `_View` step. The listings (the schemas, then
/// one per schema, at most [`MAX_LISTINGS`]) run through the connector `opts.connectors` holds
/// (it must handle `Vertica.Database`); the flag says the listing stopped at [`MAX_ITEMS`] items
/// or [`MAX_LISTINGS`] listings.
pub fn vertica(server: &str, database: &str, opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    schema_items(vertica_source(server, database), opts)
}

/// The source call of a Data Virtuality virtual database: `DataVirtuality.Database(server,
/// database)`, the function of Power Query's Data Virtuality LDW connector (Microsoft Learn).
pub fn datavirtuality_source(server: &str, database: &str) -> String {
    format!(
        "DataVirtuality.Database({}, {})",
        m_literal(server),
        m_literal(database)
    )
}

/// The Navigator of a Data Virtuality virtual database (docs/formats/data-virtuality.md),
/// navigated by `Name` and `Kind` as [`vertica`]'s: the tables and views of each schema, named
/// `schema.table`. The listings run through the connector `opts.connectors` holds (it must
/// handle `DataVirtuality.Database`).
pub fn datavirtuality(
    server: &str,
    database: &str,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    schema_items(datavirtuality_source(server, database), opts)
}

/// The source call of an IBM Netezza database: `Netezza.Database(server, database)`, the
/// function of Power Query's IBM Netezza connector (Microsoft Learn).
pub fn netezza_source(server: &str, database: &str) -> String {
    format!("Netezza.Database({}, {})", m_literal(server), m_literal(database))
}

/// The Navigator of an IBM Netezza database (docs/formats/netezza.md), flat as the connector
/// navigates by default: as [`postgresql`]'s, each table or view named `schema.table` and reached
/// by `Schema` and `Item`. The listing runs through the connector `opts.connectors` holds (it
/// must handle `Netezza.Database`).
pub fn netezza(server: &str, database: &str, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    database_items(netezza_source(server, database), false, opts)
}

/// The source call of an Exasol cluster: `Exasol.Database(server, encrypted)`, the function of
/// Power Query's Exasol connector (Microsoft Learn), `encrypted` `"Yes"` or `"No"`.
pub fn exasol_source(server: &str, encrypted: bool) -> String {
    format!(
        "Exasol.Database({}, \"{}\")",
        m_literal(server),
        if encrypted { "Yes" } else { "No" }
    )
}

/// The Navigator of an Exasol cluster (docs/formats/exasol.md), navigated by `Name` and `Kind` as
/// [`vertica`]'s: the tables and views of each schema, named `schema.table`. The listings run
/// through the connector `opts.connectors` holds (it must handle `Exasol.Database`).
pub fn exasol(server: &str, encrypted: bool, opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    schema_items(exasol_source(server, encrypted), opts)
}

/// The tables and views of each schema of a two-level source (`Kind` `Schema`, then `Table` or
/// `View`), named `schema.table`, each with a `Source` step, a `<schema>_Schema` step and a
/// `<table>_Table` or `_View` step; see [`vertica`].
fn schema_items(source: String, opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    level_items(source, "Schema", opts)
}

/// As [`schema_items`], over a first level of `Kind` `level` (`Schema`, `Database`).
fn level_items(source: String, level: &str, opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    let schemas = nav_rows(&source, opts)?;
    let mut out = Vec::new();
    for (i, (schema, _)) in schemas.iter().filter(|(_, k)| k == level).enumerate() {
        // the schemas' listing was the first
        if i + 1 >= MAX_LISTINGS {
            return Ok((out, true));
        }
        let schema_step = m_field(&format!("{schema}_{level}"));
        for (table, kind) in nav_rows(&nav_step(&source, schema, level), opts)? {
            if kind != "Table" && kind != "View" {
                continue;
            }
            if out.len() >= MAX_ITEMS {
                return Ok((out, true));
            }
            let table_step = m_field(&format!("{table}_{kind}"));
            let steps = vec![
                ("Source".to_string(), source.clone()),
                (schema_step.clone(), nav_step("Source", schema, level)),
                (table_step.clone(), nav_step(&schema_step, &table, &kind)),
            ];
            out.push(NavItem {
                name: format!("{schema}.{table}"),
                kind,
                m: let_text(&steps, &table_step),
                hidden: false,
                error: None,
            });
        }
    }
    Ok((out, false))
}

/// The source call of a ClickHouse server: `ClickHouse.Database(server, port[, database])`, the
/// function of Power Query's ClickHouse connector (Microsoft Learn).
pub fn clickhouse_source(server: &str, port: u16, database: Option<&str>) -> String {
    match database {
        Some(d) => format!(
            "ClickHouse.Database({}, {port}, {})",
            m_literal(server),
            m_literal(d)
        ),
        None => format!("ClickHouse.Database({}, {port})", m_literal(server)),
    }
}

/// The Navigator of a ClickHouse server (docs/formats/clickhouse.md), navigated by `Name` and
/// `Kind`: the tables and views of each database (of `database` alone when given), named
/// `database.table`, each with a `Source` step, a `<database>_Database` step and a `<table>_Table`
/// or `_View` step. The listings (the databases, then one per database, at most
/// [`MAX_LISTINGS`]) run through the connector `opts.connectors` holds (it must handle
/// `ClickHouse.Database`); the flag says the listing stopped at [`MAX_ITEMS`] items or
/// [`MAX_LISTINGS`] listings.
pub fn clickhouse(
    server: &str,
    port: u16,
    database: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    let source = clickhouse_source(server, port, database);
    let databases = nav_rows(&source, opts)?;
    let mut out = Vec::new();
    for (i, (db, _)) in databases.iter().filter(|(_, k)| k == "Database").enumerate() {
        // the databases' listing was the first
        if i + 1 >= MAX_LISTINGS {
            return Ok((out, true));
        }
        let db_step = m_field(&format!("{db}_Database"));
        for (table, kind) in nav_rows(&nav_step(&source, db, "Database"), opts)? {
            if kind != "Table" && kind != "View" {
                continue;
            }
            if out.len() >= MAX_ITEMS {
                return Ok((out, true));
            }
            let table_step = m_field(&format!("{table}_{kind}"));
            let steps = vec![
                ("Source".to_string(), source.clone()),
                (db_step.clone(), nav_step("Source", db, "Database")),
                (table_step.clone(), nav_step(&db_step, &table, &kind)),
            ];
            out.push(NavItem {
                name: format!("{db}.{table}"),
                kind,
                m: let_text(&steps, &table_step),
                hidden: false,
                error: None,
            });
        }
    }
    Ok((out, false))
}

/// The source call of an Azure Data Explorer cluster, Power Query's Azure Data Explorer (Kusto)
/// connector's functions (Microsoft Learn): `AzureDataExplorer.Contents(cluster, database)` for
/// one database, else `AzureDataExplorer.Databases(cluster)`.
pub fn kusto_source(cluster: &str, database: Option<&str>) -> String {
    match database {
        Some(d) => format!(
            "AzureDataExplorer.Contents({}, {})",
            m_literal(cluster),
            m_literal(d)
        ),
        None => format!("AzureDataExplorer.Databases({})", m_literal(cluster)),
    }
}

/// The source call of an Azure Resource Graph query (Learn's connector page):
/// `AzureResourceGraph.Query(query, scope, subscription, managementGroup, options)`, the
/// arguments after the query given as text (or `null`) up to the last one set, the options record
/// `[resultTruncated = false]` only when all records are asked.
pub fn resource_graph_source(
    query: &str,
    scope: Option<&str>,
    subscriptions: Option<&str>,
    groups: Option<&str>,
    all_records: bool,
) -> String {
    let text = |v: Option<&str>| v.map_or_else(|| "null".to_string(), m_literal);
    let mut args = vec![
        m_literal(query),
        text(scope),
        text(subscriptions),
        text(groups),
        if all_records {
            "[resultTruncated = false]".to_string()
        } else {
            "null".to_string()
        },
    ];
    while args.len() > 1 && args.last().is_some_and(|a| a == "null") {
        args.pop();
    }
    format!("AzureResourceGraph.Query({})", args.join(", "))
}

/// The Navigator of an Azure Resource Graph query (docs/formats/resource-graph.md): one item
/// named `Query`, its `m` one `Source` step, the call `source`
/// ([`resource_graph_source`]). The query runs once through the connector `opts.connectors`
/// holds, so a refused query, scope or sign-in shows here; the item's column names are returned
/// with it.
pub fn resource_graph(source: &str, opts: &SourceOptions) -> Result<(NavItem, Vec<String>), Error> {
    let table = super::load_m_with(source, opts)?;
    let columns = table.columns().iter().map(|c| c.name.clone()).collect();
    let steps = vec![("Source".to_string(), source.to_string())];
    Ok((
        NavItem {
            name: "Query".into(),
            kind: "Table".into(),
            m: let_text(&steps, "Source"),
            hidden: false,
            error: None,
        },
        columns,
    ))
}

/// A calendar date as (year, month, day).
pub type CivilDate = (i32, u8, u8);

/// The source call of an Azure Cost Management scope (Learn's connector page):
/// `AzureCostManagement.Tables(scope, scopeValue, numberOfMonths)`, with the options record
/// `[startDate = #date(…), endDate = #date(…)]` when dates (year, month, day) are given.
pub fn cost_management_source(
    scope: &str,
    value: &str,
    months: u32,
    dates: Option<(CivilDate, CivilDate)>,
) -> String {
    let mut args = vec![m_literal(scope), m_literal(value), months.to_string()];
    if let Some((s, e)) = dates {
        let d = |(y, m, d): CivilDate| format!("#date({y}, {m}, {d})");
        args.push(format!("[startDate = {}, endDate = {}]", d(s), d(e)));
    }
    format!("AzureCostManagement.Tables({})", args.join(", "))
}

/// The query of a table of an Azure Cost Management call `source`
/// ([`cost_management_source`]): a `Source` step, then the table picked by its navigation key
/// (`Source{[Key="riusagedetails"]}[Data]`, as Learn's sample does), named after the table.
pub fn cost_management_item(source: &str, name: &str, key: &str) -> String {
    let step = m_field(name);
    let steps = vec![
        ("Source".to_string(), source.to_string()),
        (step.clone(), format!("Source{{[Key={}]}}[Data]", m_literal(key))),
    ];
    let_text(&steps, &step)
}

/// The source call of an Azure Cosmos DB account (Power BI Desktop's Azure Cosmos DB v1
/// connector): `DocumentDB.Contents(url)`, then the database and the collection when given.
pub fn cosmosdb_source(url: &str, database: Option<&str>, collection: Option<&str>) -> String {
    let mut args = vec![m_literal(url)];
    args.extend(database.map(m_literal));
    args.extend(collection.map(m_literal));
    format!("DocumentDB.Contents({})", args.join(", "))
}

/// The `id` column of the table `expr` evaluates to.
fn ids(expr: &str, opts: &SourceOptions) -> Result<Vec<String>, Error> {
    let t = super::load_m_with(&format!("Table.SelectColumns({expr}, {{\"id\"}})"), opts)?;
    Ok((0..t.row_count())
        .filter_map(|i| match t.column("id").and_then(|c| c.values.get(i)) {
            Some(crate::CellValue::Text(s)) => Some(s.clone()),
            _ => None,
        })
        .collect())
}

/// The Navigator of an Azure Cosmos DB account (docs/formats/cosmosdb.md): the collections of
/// each database (of `database` alone when given), named `database.collection`, each item's `m`
/// one `Source` step, `DocumentDB.Contents(url, database, collection)`: its `Document` records.
/// The listings (the databases, then one per database, at most [`MAX_LISTINGS`]) run through the
/// connector `opts.connectors` holds; the flag says the listing stopped at [`MAX_ITEMS`] items or
/// [`MAX_LISTINGS`] listings.
pub fn cosmosdb(
    url: &str,
    database: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    let databases = match database {
        Some(d) => vec![d.to_string()],
        None => ids(&cosmosdb_source(url, None, None), opts)?,
    };
    let mut out = Vec::new();
    for (i, db) in databases.iter().enumerate() {
        if i + 1 >= MAX_LISTINGS {
            return Ok((out, true));
        }
        for coll in ids(&cosmosdb_source(url, Some(db), None), opts)? {
            if out.len() >= MAX_ITEMS {
                return Ok((out, true));
            }
            let steps = vec![("Source".to_string(), cosmosdb_source(url, Some(db), Some(&coll)))];
            out.push(NavItem {
                name: format!("{db}.{coll}"),
                kind: "Table".into(),
                m: let_text(&steps, "Source"),
                hidden: false,
                error: None,
            });
        }
    }
    Ok((out, false))
}

/// The source call of an Active Directory forest: `ActiveDirectory.Domains(domain)`.
pub fn active_directory_source(domain: &str) -> String {
    format!("ActiveDirectory.Domains({})", m_literal(domain))
}

/// The Navigator of an Active Directory forest (docs/formats/active-directory.md): the object
/// categories of each domain of the forest `domain` names, named `domain.category`, each with a
/// `Source` step, a step per domain (`Source{[Name = domain]}[Data]`) and a step per category
/// (`…{[Name = category]}[Data]`): its objects. The listings (the domains, then one per domain,
/// at most [`MAX_LISTINGS`]) run through the connector `opts.connectors` holds; the flag says
/// the listing stopped at [`MAX_ITEMS`] items or [`MAX_LISTINGS`] listings.
pub fn active_directory(domain: &str, opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    let source = active_directory_source(domain);
    let mut out = Vec::new();
    for (i, (name, _)) in nav_rows(&source, opts)?.into_iter().enumerate() {
        if i + 1 >= MAX_LISTINGS {
            return Ok((out, true));
        }
        let domain_step = m_field(&name);
        for (category, kind) in nav_rows(&name_step(&source, &name), opts)? {
            if out.len() >= MAX_ITEMS {
                return Ok((out, true));
            }
            let category_step = m_field(&category);
            let steps = vec![
                ("Source".to_string(), source.clone()),
                (domain_step.clone(), name_step("Source", &name)),
                (category_step.clone(), name_step(&domain_step, &category)),
            ];
            out.push(NavItem {
                name: format!("{name}.{category}"),
                kind,
                m: let_text(&steps, &category_step),
                hidden: false,
                error: None,
            });
        }
    }
    Ok((out, false))
}

/// The source call of the Azure Cosmos DB v2 connector: `CosmosDB.Contents(host)`
/// (docs/formats/cosmosdb.md).
pub fn cosmosdb_v2_source(host: &str) -> String {
    format!("CosmosDB.Contents({})", m_literal(host))
}

/// The Navigator of an Azure Cosmos DB account through the v2 connector
/// (docs/formats/cosmosdb.md): the containers of each database, named `database.container`,
/// navigated by `Name` and `Kind` (`Database`, then `Table`), each with a `Source` step, a
/// `<database>_Database` step and a `<container>_Table` step. The listings run through the
/// connector `opts.connectors` holds (it must handle `CosmosDB.Contents`); the flag says the
/// listing stopped at [`MAX_ITEMS`] items or [`MAX_LISTINGS`] listings.
pub fn cosmosdb_v2(host: &str, opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    level_items(cosmosdb_v2_source(host), "Database", opts)
}

/// The source call of the Delta Sharing connector: `DeltaSharing.Contents(host)`
/// (docs/formats/delta-sharing.md).
pub fn delta_sharing_source(host: &str) -> String {
    format!("DeltaSharing.Contents({})", m_literal(host))
}

/// The Navigator of a Delta Sharing server (docs/formats/delta-sharing.md): the tables of each
/// schema of each share (of `share` alone when given), named `share.schema.table`, navigated by
/// `Name` and `Kind` (`Share`, `Schema`, then `Table`), each with a `Source` step, a
/// `<share>_Share` step, a `<schema>_Schema` step and a `<table>_Table` step. The listings run
/// through the connector `opts.connectors` holds (it must handle `DeltaSharing.Contents`); the
/// flag says the listing stopped at [`MAX_ITEMS`] items or [`MAX_LISTINGS`] listings.
pub fn delta_sharing(
    host: &str,
    share: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    catalog_items(delta_sharing_source(host), share, Some("Share"), opts)
}

/// The source call of the FHIR connector: `Fhir.Contents(url, searchQuery)`, the search query
/// `null` when none is given, as Learn's examples write it (docs/formats/fhir.md).
pub fn fhir_source(url: &str, search_query: Option<&str>) -> String {
    format!(
        "Fhir.Contents({}, {})",
        m_literal(url),
        search_query.map_or_else(|| "null".to_string(), m_literal)
    )
}

/// The Navigator of a FHIR server (docs/formats/fhir.md): its resource types (the searched type
/// alone with a search query), each with a `Source` step and a `<Type>` step navigated by `Name`
/// (Learn's `Source{[Name = "Patient"]}[Data]`). The listing runs through the connector
/// `opts.connectors` holds (it must handle `Fhir.Contents`); the flag says it stopped at
/// [`MAX_ITEMS`] items.
pub fn fhir(
    url: &str,
    search_query: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    let source = fhir_source(url, search_query);
    let mut out = Vec::new();
    for (ty, kind) in nav_rows(&source, opts)? {
        if out.len() >= MAX_ITEMS {
            return Ok((out, true));
        }
        let step = m_field(&ty);
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (step.clone(), name_step("Source", &ty)),
        ];
        out.push(NavItem {
            name: ty,
            kind,
            m: let_text(&steps, &step),
            hidden: false,
            error: None,
        });
    }
    Ok((out, false))
}

/// The key lookup `{[Name = name]}[Data]` on `of` (Learn's navigation by name).
fn name_step(of: &str, name: &str) -> String {
    format!("{of}{{[Name={}]}}[Data]", m_literal(name))
}

/// The Navigator of a KQL database of Fabric (docs/formats/fabric.md): as [`kusto`]'s of one database, over
/// `AzureDataExplorer.KqlDatabase(query URI, database)`, the function of Power Query's KQL Database connector.
pub fn kql_database(
    cluster: &str,
    database: &str,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    let source = format!(
        "AzureDataExplorer.KqlDatabase({}, {})",
        m_literal(cluster),
        m_literal(database)
    );
    kusto_items(source, Some(database), opts)
}

/// The Navigator of an Azure Data Explorer cluster (docs/formats/kusto.md), navigated by `Name`:
/// the tables of each database (of `database` alone when given), named `database.table`, each
/// with a `Source` step, a `<database>_Database` step when the cluster's databases are listed,
/// and a `<table>_Table` step. The listings (the databases, then one per database, at most
/// [`MAX_LISTINGS`]) run through the connector `opts.connectors` holds (it must handle
/// `AzureDataExplorer.Contents` and `.Databases`); the flag says the listing stopped at
/// [`MAX_ITEMS`] items or [`MAX_LISTINGS`] listings.
pub fn kusto(
    cluster: &str,
    database: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    kusto_items(kusto_source(cluster, database), database, opts)
}

fn kusto_items(
    source: String,
    database: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    let databases: Vec<String> = match database {
        Some(d) => vec![d.to_string()],
        None => nav_rows(&source, opts)?
            .into_iter()
            .filter(|(_, k)| k == "Database")
            .map(|(n, _)| n)
            .collect(),
    };
    let mut out = Vec::new();
    for (i, db) in databases.iter().enumerate() {
        if i + 1 >= MAX_LISTINGS {
            return Ok((out, true));
        }
        let db_step = m_field(&format!("{db}_Database"));
        let listing = match database {
            Some(_) => source.clone(),
            None => name_step(&source, db),
        };
        for (table, kind) in nav_rows(&listing, opts)? {
            if kind != "Table" {
                continue;
            }
            if out.len() >= MAX_ITEMS {
                return Ok((out, true));
            }
            let table_step = m_field(&format!("{table}_Table"));
            let mut steps = vec![("Source".to_string(), source.clone())];
            let parent = if database.is_some() {
                "Source".to_string()
            } else {
                steps.push((db_step.clone(), name_step("Source", db)));
                db_step.clone()
            };
            steps.push((table_step.clone(), name_step(&parent, &table)));
            out.push(NavItem {
                name: format!("{db}.{table}"),
                kind,
                m: let_text(&steps, &table_step),
                hidden: false,
                error: None,
            });
        }
    }
    Ok((out, false))
}

/// The source call of a Snowflake account:`Snowflake.Databases(server, warehouse, [Role = …,
/// Implementation = "2.0"])`, the role only when one is given.
pub fn snowflake_source(server: &str, warehouse: &str, role: Option<&str>) -> String {
    let role = role.map_or(String::new(), |r| format!("Role={}, ", m_literal(r)));
    format!(
        "Snowflake.Databases({}, {}, [{role}Implementation=\"2.0\"])",
        m_literal(server),
        m_literal(warehouse)
    )
}

/// The source call of a Databricks SQL warehouse: `Databricks.Catalogs(host, httpPath, options)`
/// for an Azure Databricks workspace (`*.azuredatabricks.net`), `DatabricksMultiCloud.Catalogs`
/// for the others, with the options record Desktop writes (none of them set).
pub fn databricks_source(host: &str, http_path: &str) -> String {
    let h = host.trim().trim_end_matches('/').to_ascii_lowercase();
    let h = h.split(':').next().unwrap_or(&h);
    let function = if h.ends_with(".azuredatabricks.net") {
        "Databricks.Catalogs"
    } else {
        "DatabricksMultiCloud.Catalogs"
    };
    format!(
        "{function}({}, {}, [Catalog=null, Database=null, EnableAutomaticProxyDiscovery=null])",
        m_literal(host),
        m_literal(http_path)
    )
}

/// The source call of a Starburst (Trino) coordinator: `StarburstPresto.Contents(host, port[,
/// [Catalog = …]])`, the function of Power Query's Starburst connector (Microsoft Learn), the
/// options record only with a catalog.
pub fn starburst_source(host: &str, port: u16, catalog: Option<&str>) -> String {
    starburst_call("StarburstPresto.Contents", host, port, catalog)
}

/// The source call of a Starburst coordinator secured by Microsoft Entra ID:
/// `StarburstAad.Contents(host, port[, [Catalog = …]])` (Microsoft Learn, *Starburst secured by
/// Entra ID*), as [`starburst_source`].
pub fn starburst_aad_source(host: &str, port: u16, catalog: Option<&str>) -> String {
    starburst_call("StarburstAad.Contents", host, port, catalog)
}

fn starburst_call(function: &str, host: &str, port: u16, catalog: Option<&str>) -> String {
    match catalog {
        Some(c) => format!(
            "{function}({}, {port}, [Catalog={}])",
            m_literal(host),
            m_literal(c)
        ),
        None => format!("{function}({}, {port})", m_literal(host)),
    }
}

/// The Navigator of a Starburst (Trino) coordinator (docs/formats/trino.md): as [`snowflake`]'s,
/// over its catalogs (`Kind = "Database"`; only `catalog` when given), their schemas and their
/// tables and views, named `catalog.schema.table`. The listings run through the connector
/// `opts.connectors` holds (it must handle `StarburstPresto.Contents`).
pub fn starburst(
    host: &str,
    port: u16,
    catalog: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    catalog_items(
        starburst_source(host, port, catalog),
        catalog,
        Some("Database"),
        opts,
    )
}

/// [`starburst`]'s Navigator over `StarburstAad.Contents` (the connector must handle it).
pub fn starburst_aad(
    host: &str,
    port: u16,
    catalog: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    catalog_items(
        starburst_aad_source(host, port, catalog),
        catalog,
        Some("Database"),
        opts,
    )
}

/// The source call of an Amazon Athena DSN: `AmazonAthena.Databases(dsn)`, the function of
/// Power Query's Amazon Athena connector (Microsoft Learn), without a role.
pub fn amazon_athena_source(dsn: &str) -> String {
    format!("AmazonAthena.Databases({})", m_literal(dsn))
}

/// The Navigator of an Amazon Athena DSN (docs/formats/amazon-athena.md): as [`snowflake`]'s,
/// over its data catalogs (`Kind = "Database"`), their databases (`"Schema"`) and their tables
/// and views, named `catalog.database.table`. The listings run through the connector
/// `opts.connectors` holds (it must handle `AmazonAthena.Databases`).
pub fn amazon_athena(dsn: &str, opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    catalog_items(amazon_athena_source(dsn), None, Some("Database"), opts)
}

/// The source call of an OpenSearch cluster: `function(server, port, useSsl)`, the three
/// parameters of Microsoft Learn's OpenSearch Project and Amazon OpenSearch Service pages
/// (`function` is `OpenSearchProject.Contents` or `AmazonOpenSearchService.Contents`).
pub fn opensearch_source(function: &str, server: &str, port: u16, use_ssl: bool) -> String {
    format!("{function}({}, {port}, {use_ssl})", m_literal(server))
}

/// The Navigator of an OpenSearch cluster (docs/formats/opensearch.md), the source call
/// [`opensearch_source`] writes: its indexes as one flat list, each with a `Source` step and a
/// `<index>_Table` step navigated by `Name` and `Kind` (BIcraft's shape; Desktop's was not
/// compared). The listing runs through the connector `opts.connectors` holds; the flag says it
/// stopped at [`MAX_ITEMS`] items.
pub fn opensearch(source: String, opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    hive_llap(source, opts)
}

/// The source call of an Elasticsearch cluster: `ElasticSearch.Database(url)`, Microsoft Learn's
/// required parameter, or `ElasticSearch.Database(url, keyColumnName)` with the column that holds
/// each document's identifier (none: the identifiers are not read).
pub fn elasticsearch_source(url: &str, key_column: Option<&str>) -> String {
    match key_column {
        Some(k) => format!("ElasticSearch.Database({}, {})", m_literal(url), m_literal(k)),
        None => format!("ElasticSearch.Database({})", m_literal(url)),
    }
}

/// The Navigator of an Elasticsearch cluster (docs/formats/opensearch.md, *Elasticsearch*), the
/// source call [`elasticsearch_source`] writes: its indexes as one flat list, each with a
/// `Source` step and a `<index>_Table` step navigated by `Name` and `Kind` (BIcraft's shape; Learn
/// shows none and Desktop's was not compared). The listing runs through the connector
/// `opts.connectors` holds; the flag says it stopped at [`MAX_ITEMS`] items.
pub fn elasticsearch(source: String, opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    hive_llap(source, opts)
}

/// The source call of an AtScale XMLA endpoint: `AtScale.Cubes(server)`, Microsoft Learn's
/// required parameter (docs/formats/xmla.md, *AtScale*).
pub fn atscale_source(server: &str) -> String {
    format!("AtScale.Cubes({})", m_literal(server))
}

/// Why a cube item does not load as it is.
const A_CUBE: &str = "a cube's rows are its views: add its dimensions and measures with Cube.Transform \
                      (Cube.AddAndExpandDimensionColumn, Cube.AddMeasureColumn) to load it";

/// The Navigator of an AtScale XMLA endpoint (docs/formats/xmla.md, *AtScale*), the source call
/// [`atscale_source`] writes: the cubes and perspectives of each catalog (an AtScale project),
/// named `catalog.view`, `Kind` `Cube` or `Perspective`, each with a `Source` step, a
/// `<catalog>_Database` step navigated by `Name` and `Kind`, then the cube and the view by `Id`
/// (BIcraft's shape; Learn shows none and Desktop's was not compared). A cube's rows are its views,
/// so each item carries the reason it does not load until Cube.Transform picks its columns
/// ([`atscale_view`] writes that step). The listings run through the connector `opts.connectors`
/// holds; the flag says it stopped at [`MAX_ITEMS`] items or [`MAX_LISTINGS`] listings.
pub fn atscale(server: &str, opts: &SourceOptions) -> Result<(Vec<CubeItem>, bool), Error> {
    cube_items(&atscale_source(server), None, opts)
}

/// The source call of an Analysis Services endpoint: `AnalysisServices.Databases(server)`, or
/// `AnalysisServices.Database(server, database)` for one database (docs/formats/xmla.md, *Cubes*).
pub fn analysis_services_source(server: &str, database: Option<&str>) -> String {
    match database {
        Some(db) => format!(
            "AnalysisServices.Database({}, {})",
            m_literal(server),
            m_literal(db)
        ),
        None => format!("AnalysisServices.Databases({})", m_literal(server)),
    }
}

/// The Navigator of an Analysis Services endpoint (docs/formats/xmla.md, *Cubes*), the source call
/// [`analysis_services_source`] writes: the cubes and perspectives of each database (of
/// `database` alone when given), named `database.view`, as [`atscale`]'s, each carrying the reason
/// it does not load until Cube.Transform picks its columns ([`analysis_services_view`]). With a
/// database the cubes are the source's own rows (`Source{[Id=…]}[Data]`), without one each
/// database is a `<database>_Database` step navigated by `Name` and `Kind`.
pub fn analysis_services(
    server: &str,
    database: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<CubeItem>, bool), Error> {
    cube_items(&analysis_services_source(server, database), database, opts)
}

/// An item of a cube Navigator ([`atscale`], [`analysis_services`]) and the names that reach it.
#[derive(Debug, Clone, PartialEq)]
pub struct CubeItem {
    pub item: NavItem,
    /// The database (an AtScale catalog), the cube, and the view: the cube itself or one of its
    /// perspectives.
    pub database: String,
    pub cube: String,
    pub view: String,
}

/// The steps reaching the view `view` (of kind `Cube` or `Perspective`) of the cube `cube` in the
/// database `catalog` under `source` (its own rows when `database` names it).
fn cube_steps(
    source: &str,
    database: Option<&str>,
    catalog: &str,
    cube: &str,
    view: &str,
    kind: &str,
) -> Vec<(String, String)> {
    let by_id = |of: &str, id: &str| format!("{of}{{[Id={}]}}[Data]", m_literal(id));
    let mut steps = vec![("Source".to_string(), source.to_string())];
    let catalog_step = if database.is_some() {
        "Source".to_string()
    } else {
        let step = m_field(&format!("{catalog}_Database"));
        steps.push((step.clone(), nav_step("Source", catalog, "Database")));
        step
    };
    let cube_step = m_field(&format!("{cube}_Cube"));
    steps.push((cube_step.clone(), by_id(&catalog_step, cube)));
    // the cube's own view is a step of its own name and kind
    let view_step = m_field(&format!("{view}_{kind}"));
    if view_step != cube_step {
        steps.push((view_step, by_id(&cube_step, view)));
    } else if let Some(last) = steps.last_mut() {
        last.1 = by_id(&last.1, view);
    }
    steps
}

/// The cubes and perspectives under `source`: each of its databases' (`Kind` `Database`), or its
/// own when it is the one database `database` names.
fn cube_items(
    source: &str,
    database: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<CubeItem>, bool), Error> {
    let by_id = |of: &str, id: &str| format!("{of}{{[Id={}]}}[Data]", m_literal(id));
    // each database: its name and its expression
    let databases: Vec<(String, String)> = match database {
        Some(db) => vec![(db.to_string(), source.to_string())],
        None => nav_rows(source, opts)?
            .into_iter()
            .filter(|(_, k)| k == "Database")
            .map(|(catalog, _)| {
                let expr = nav_step(source, &catalog, "Database");
                (catalog, expr)
            })
            .collect(),
    };
    let mut listings = 1usize;
    let mut out = Vec::new();
    for (catalog, catalog_expr) in databases {
        for (cube, _) in nav_rows(&catalog_expr, opts)?.iter().filter(|(_, k)| k == "Cube") {
            listings += 2;
            if listings > MAX_LISTINGS {
                return Ok((out, true));
            }
            for (view, kind) in nav_rows(&by_id(&catalog_expr, cube), opts)? {
                if out.len() >= MAX_ITEMS {
                    return Ok((out, true));
                }
                let steps = cube_steps(source, database, &catalog, cube, &view, &kind);
                let last = steps.last().map(|(n, _)| n.clone()).unwrap_or_default();
                out.push(CubeItem {
                    item: NavItem {
                        name: format!("{catalog}.{view}"),
                        kind,
                        m: let_text(&steps, &last),
                        hidden: false,
                        error: Some(A_CUBE.to_string()),
                    },
                    database: catalog.clone(),
                    cube: cube.clone(),
                    view,
                });
            }
        }
    }
    Ok((out, false))
}

/// A view of a cube chosen in the Navigator ([`atscale_view`], [`analysis_services_view`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CubeView {
    /// `Cube` (the cube itself) or `Perspective`.
    pub kind: String,
    /// What the cube holds, read from the source.
    pub fields: crate::connect::CubeFields,
    /// The query: the steps reaching the view, then a `Cube.Transform` step adding the chosen
    /// levels and measures (none chosen: the steps alone).
    pub m: String,
    /// Why the query does not load: no field chosen.
    pub error: Option<String>,
}

/// Most fields one view may add (the evaluator's cap on a cube view's columns).
const MAX_VIEW_FIELDS: usize = 256;

/// The view of the cube `cube` (or its perspective `view`) of the AtScale catalog `catalog` with
/// the levels and measures `chosen` (unique names): see [`cube_view`].
pub fn atscale_view(
    server: &str,
    catalog: &str,
    cube: &str,
    view: &str,
    chosen: &[String],
    opts: &SourceOptions,
) -> Result<CubeView, Error> {
    cube_view(&atscale_source(server), None, catalog, cube, view, chosen, opts)
}

/// The view of the cube `cube` (or its perspective `view`) of the database `catalog` of an
/// Analysis Services endpoint (the Navigator of `database` alone when given, which must then be
/// `catalog`) with the levels and measures `chosen`: see [`cube_view`].
pub fn analysis_services_view(
    server: &str,
    database: Option<&str>,
    catalog: &str,
    cube: &str,
    view: &str,
    chosen: &[String],
    opts: &SourceOptions,
) -> Result<CubeView, Error> {
    if database.is_some_and(|d| d != catalog) {
        return Err(Error::UnsupportedSource(format!(
            "the view's database `{}` is not the database `{}` the Navigator lists",
            clip_name(catalog),
            clip_name(database.unwrap_or_default())
        )));
    }
    let source = analysis_services_source(server, database);
    cube_view(&source, database, catalog, cube, view, chosen, opts)
}

/// At most 80 characters of a name, for a message.
fn clip_name(s: &str) -> String {
    let mut out: String = s.chars().take(80).collect();
    if s.chars().nth(80).is_some() {
        out.push('…');
    }
    out
}

/// The fields of a cube's view, read through the connector `opts.connectors` holds, and the
/// query of the view of the levels and measures `chosen` (unique names, each a level or a
/// measure of the cube, in any order): the navigation steps, then `#"Added Items" =
/// Cube.Transform(view, {…})` with one `Cube.AddAndExpandDimensionColumn` per dimension (its
/// chosen levels in the cube's order, each column named `<dimension>.<level>` by their captions)
/// then one `Cube.AddMeasureColumn` per measure (named by its caption), in the cube's order;
/// column names made unique with ` (2)`, ` (3)`…. BIcraft's shape (docs/formats/xmla.md,
/// *Navigator*); Desktop's was not compared. Two levels of one hierarchy are written as chosen:
/// the connector refuses that view when it runs.
fn cube_view(
    source: &str,
    database: Option<&str>,
    catalog: &str,
    cube: &str,
    view: &str,
    chosen: &[String],
    opts: &SourceOptions,
) -> Result<CubeView, Error> {
    if chosen.len() > MAX_VIEW_FIELDS {
        return Err(Error::LimitExceeded(format!(
            "a cube view of more than {MAX_VIEW_FIELDS} fields"
        )));
    }
    let kind = if view == cube { "Cube" } else { "Perspective" };
    let mut steps = cube_steps(source, database, catalog, cube, view, kind);
    let last = steps.last().map(|(n, _)| n.clone()).unwrap_or_default();
    let fields = super::cube_fields(&let_text(&steps, &last), opts)?;
    let known = |name: &str| {
        fields
            .dimensions
            .iter()
            .flat_map(|d| &d.hierarchies)
            .flat_map(|h| &h.levels)
            .any(|(n, _)| n == name)
            || fields.measures.iter().any(|m| m.name == name)
    };
    if let Some(bad) = chosen.iter().find(|c| !known(c)) {
        return Err(Error::Evaluation {
            reason: "Expression.Error".into(),
            message: format!(
                "the cube `{}` has no level or measure `{}`",
                clip_name(view),
                clip_name(bad)
            ),
        });
    }
    if chosen.is_empty() {
        return Ok(CubeView {
            kind: kind.into(),
            m: let_text(&steps, &last),
            fields,
            error: Some(A_CUBE.to_string()),
        });
    }
    let mut used: Vec<String> = Vec::new();
    let mut unique = |name: String| {
        let base = if name.trim().is_empty() {
            "Column".to_string()
        } else {
            name
        };
        let name = std::iter::once(base.clone())
            .chain((2..=MAX_VIEW_FIELDS + 1).map(|i| format!("{base} ({i})")))
            .find(|n| !used.contains(n))
            .unwrap_or(base);
        used.push(name.clone());
        name
    };
    let mut parts = Vec::new();
    for d in &fields.dimensions {
        let mut levels = Vec::new();
        let mut names = Vec::new();
        for (level, caption) in d.hierarchies.iter().flat_map(|h| &h.levels) {
            if chosen.contains(level) && !levels.contains(&m_literal(level)) {
                levels.push(m_literal(level));
                names.push(m_literal(&unique(format!("{}.{caption}", d.caption))));
            }
        }
        if !levels.is_empty() {
            parts.push(format!(
                "{{Cube.AddAndExpandDimensionColumn, {}, {{{}}}, {{{}}}}}",
                m_literal(&d.name),
                levels.join(", "),
                names.join(", ")
            ));
        }
    }
    for m in &fields.measures {
        if chosen.contains(&m.name) {
            parts.push(format!(
                "{{Cube.AddMeasureColumn, {}, {}}}",
                m_literal(&unique(m.caption.clone())),
                m_literal(&m.name)
            ));
        }
    }
    let step = m_field("Added Items");
    steps.push((
        step.clone(),
        format!("Cube.Transform({last}, {{{}}})", parts.join(", ")),
    ));
    Ok(CubeView {
        kind: kind.into(),
        m: let_text(&steps, &step),
        fields,
        error: None,
    })
}

/// Most listings (one statement each) a Snowflake or Databricks Navigator runs.
const MAX_LISTINGS: usize = 200;

/// The Navigator of a Snowflake account (docs/formats/data-sources.md, *Snowflake*): the tables
/// and views of each database's schemas (only `database`'s when given), named
/// `database.schema.table`, each with the navigation query Desktop writes (`Source =
/// Snowflake.Databases(…)`, then `<db>_Database`, `<schema>_Schema` and `<table>_Table` (or
/// `_View`) steps). `INFORMATION_SCHEMA` is left out. The listings run through the connector
/// `opts.connectors` holds (it must handle `Snowflake.Databases`); nothing is previewed here.
/// The flag says the listing stopped at [`MAX_ITEMS`] items or [`MAX_LISTINGS`] listings.
pub fn snowflake(
    server: &str,
    warehouse: &str,
    role: Option<&str>,
    database: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    catalog_items(
        snowflake_source(server, warehouse, role),
        database,
        Some("Database"),
        opts,
    )
}

/// The Navigator of a Databricks SQL warehouse (docs/formats/data-sources.md, *Databricks*): as
/// [`snowflake`]'s, over the catalogs (only `catalog` when given) of `Databricks.Catalogs` or
/// `DatabricksMultiCloud.Catalogs` ([`databricks_source`]).
pub fn databricks(
    host: &str,
    http_path: &str,
    catalog: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    catalog_items(
        databricks_source(host, http_path),
        catalog,
        Some("Database"),
        opts,
    )
}

/// The source call of Google BigQuery: `GoogleBigQuery.Database()`, the function of Power
/// Query's Google BigQuery connector (Microsoft Learn), with `[BillingProject = …]` when a
/// billing project is given.
pub fn bigquery_source(billing_project: Option<&str>) -> String {
    match billing_project {
        Some(b) => format!("GoogleBigQuery.Database([BillingProject={}])", m_literal(b)),
        None => "GoogleBigQuery.Database()".to_string(),
    }
}

/// The Navigator of Google BigQuery (docs/formats/bigquery.md): the tables and views of each
/// dataset of each project (only `project`'s when given), named `project.dataset.table`, each
/// with a `Source` step, a project step keyed by `Name` alone (`Source{[Name="p"]}[Data]`), a
/// `<dataset>_Schema` step and a `<table>_Table` or `_View` step. The listings run through the
/// connector `opts.connectors` holds (it must handle `GoogleBigQuery.Database`); the flag says
/// the listing stopped at [`MAX_ITEMS`] items or [`MAX_LISTINGS`] listings.
pub fn bigquery(
    billing_project: Option<&str>,
    project: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    catalog_items(bigquery_source(billing_project), project, None, opts)
}

/// The advanced options of `GoogleBigQueryAad.Database` (Microsoft Learn, *Google BigQuery
/// (Microsoft Entra ID)*): each written into its options record only when given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BigQueryAadOptions {
    /// `BYOID_AudienceUri`: the Google workforce pool provider's audience.
    pub audience: Option<String>,
    /// `UseStorageApi`.
    pub use_storage_api: Option<bool>,
    /// `ConnectionTimeout` and `CommandTimeout`, in seconds.
    pub connection_timeout: Option<u32>,
    pub command_timeout: Option<u32>,
}

/// An M `#duration` of `secs` seconds.
fn m_duration(secs: u32) -> String {
    let (d, rest) = (secs / 86_400, secs % 86_400);
    format!(
        "#duration({d}, {}, {}, {})",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The source call of Google BigQuery signed in with Microsoft Entra ID:
/// `GoogleBigQueryAad.Database(billingProject)` (Microsoft Learn, *Google BigQuery (Microsoft
/// Entra ID)*), with an options record of the options given (`BYOID_AudienceUri`,
/// `UseStorageApi`, `ConnectionTimeout`, `CommandTimeout`).
pub fn bigquery_aad_source(billing_project: &str, o: &BigQueryAadOptions) -> String {
    let mut fields = Vec::new();
    if let Some(a) = &o.audience {
        fields.push(format!("BYOID_AudienceUri={}", m_literal(a)));
    }
    if let Some(u) = o.use_storage_api {
        fields.push(format!("UseStorageApi={u}"));
    }
    if let Some(t) = o.connection_timeout {
        fields.push(format!("ConnectionTimeout={}", m_duration(t)));
    }
    if let Some(t) = o.command_timeout {
        fields.push(format!("CommandTimeout={}", m_duration(t)));
    }
    if fields.is_empty() {
        format!("GoogleBigQueryAad.Database({})", m_literal(billing_project))
    } else {
        format!(
            "GoogleBigQueryAad.Database({}, [{}])",
            m_literal(billing_project),
            fields.join(", ")
        )
    }
}

/// [`bigquery`]'s Navigator over `GoogleBigQueryAad.Database` (the connector must handle it).
pub fn bigquery_aad(
    billing_project: &str,
    options: &BigQueryAadOptions,
    project: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    catalog_items(bigquery_aad_source(billing_project, options), project, None, opts)
}

/// The source call of Salesforce Objects (`Salesforce.Data`) or Salesforce Reports
/// (`Salesforce.Reports`), Power Query's Salesforce connectors' functions (Microsoft Learn):
/// the login URL, then `[ApiVersion=…]` when a version is given (digits, an optional `.` and
/// digits; anything else is left out).
pub fn salesforce_source(reports: bool, login: &str, api_version: Option<&str>) -> String {
    let function = if reports {
        "Salesforce.Reports"
    } else {
        "Salesforce.Data"
    };
    let version = api_version.map(str::trim).filter(|v| {
        let (major, minor) = v.split_once('.').unwrap_or((v, "0"));
        let digits = |s: &str| !s.is_empty() && s.len() <= 3 && s.bytes().all(|b| b.is_ascii_digit());
        digits(major) && digits(minor)
    });
    match version {
        Some(v) => format!(
            "{function}({}, [ApiVersion={}])",
            m_literal(login),
            v.strip_suffix(".0").unwrap_or(v)
        ),
        None => format!("{function}({})", m_literal(login)),
    }
}

/// The Navigator of Salesforce Objects or Salesforce Reports (docs/formats/salesforce.md): the
/// org's queryable objects by API name, or its reports by name, each with a `Source` step and a
/// step named after the item (`Source{[Name="Account"]}[Data]`). The listing runs through the
/// connector `opts.connectors` holds (it must handle `Salesforce.Data` and
/// `Salesforce.Reports`); the flag says it stopped at [`MAX_ITEMS`] items.
pub fn salesforce(
    reports: bool,
    login: &str,
    api_version: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    let source = salesforce_source(reports, login, api_version);
    let mut out = Vec::new();
    for (name, kind) in nav_rows(&source, opts)? {
        if out.len() >= MAX_ITEMS {
            return Ok((out, true));
        }
        // a report named `Source` must not name its step after the source's
        let step = m_field(if name == "Source" { "Source 1" } else { &name });
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (
                step.clone(),
                format!("Source{{[Name={}]}}[Data]", m_literal(&name)),
            ),
        ];
        out.push(NavItem {
            name,
            kind,
            m: let_text(&steps, &step),
            hidden: false,
            error: None,
        });
    }
    Ok((out, false))
}

/// The `(Name, Kind)` rows of the navigation table `expr` evaluates to.
fn nav_rows(expr: &str, opts: &SourceOptions) -> Result<Vec<(String, String)>, Error> {
    let t = super::load_m_with(
        &format!("Table.SelectColumns({expr}, {{\"Name\", \"Kind\"}})"),
        opts,
    )?;
    let text = |name: &str, i: usize| -> String {
        match t.column(name).and_then(|c| c.values.get(i)) {
            Some(crate::CellValue::Text(s)) => s.clone(),
            _ => String::new(),
        }
    };
    Ok((0..t.row_count())
        .map(|i| (text("Name", i), text("Kind", i)))
        .collect())
}

/// The key lookup `{[Name = name, Kind = kind]}[Data]` on `of`.
fn nav_step(of: &str, name: &str, kind: &str) -> String {
    format!(
        "{of}{{[Name={},Kind={}]}}[Data]",
        m_literal(name),
        m_literal(kind)
    )
}

/// The tables and views of a three-level source (database or catalog, schema, table), each with
/// its navigation query; see [`snowflake`]. The first level is keyed by `Name` and `top` (its
/// step `<name>_<top>`), or by `Name` alone when `top` is `None` (its step the name itself, as
/// BigQuery's projects).
fn catalog_items(
    source: String,
    only: Option<&str>,
    top: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    let first = |of: &str, name: &str| match top {
        Some(k) => nav_step(of, name, k),
        None => format!("{of}{{[Name={}]}}[Data]", m_literal(name)),
    };
    let mut listings = 0usize;
    let mut list = |expr: &str| -> Result<Option<Vec<(String, String)>>, Error> {
        if listings >= MAX_LISTINGS {
            return Ok(None);
        }
        listings += 1;
        nav_rows(expr, opts).map(Some)
    };
    let databases: Vec<String> = match only {
        Some(d) => vec![d.to_string()],
        None => match list(&source)? {
            Some(rows) => rows
                .into_iter()
                .filter(|(_, k)| k == top.unwrap_or("Database"))
                .map(|(n, _)| n)
                .collect(),
            None => Vec::new(),
        },
    };
    let mut out = Vec::new();
    for db in &databases {
        let db_expr = first(&source, db);
        let Some(schemas) = list(&db_expr)? else {
            return Ok((out, true));
        };
        for (schema, kind) in schemas {
            if kind != "Schema" || schema.eq_ignore_ascii_case("information_schema") {
                continue;
            }
            let schema_expr = nav_step(&db_expr, &schema, "Schema");
            let Some(tables) = list(&schema_expr)? else {
                return Ok((out, true));
            };
            for (table, kind) in tables {
                if kind != "Table" && kind != "View" {
                    continue;
                }
                if out.len() >= MAX_ITEMS {
                    return Ok((out, true));
                }
                let db_step = match top {
                    Some(k) => m_field(&format!("{db}_{k}")),
                    None => m_field(db),
                };
                let schema_step = m_field(&format!("{schema}_Schema"));
                let table_step = m_field(&format!("{table}_{kind}"));
                let steps = vec![
                    ("Source".to_string(), source.clone()),
                    (db_step.clone(), first("Source", db)),
                    (schema_step.clone(), nav_step(&db_step, &schema, "Schema")),
                    (table_step.clone(), nav_step(&schema_step, &table, &kind)),
                ];
                out.push(NavItem {
                    name: format!("{db}.{schema}.{table}"),
                    kind,
                    m: let_text(&steps, &table_step),
                    hidden: false,
                    error: None,
                });
            }
        }
    }
    Ok((out, false))
}

/// The items of the database a source call opens: its tables and views (`Schema`, `Item`), or
/// with a native query (`native`) one item `Query1`, the source call itself.
fn database_items(source: String, native: bool, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    if native {
        return Ok(vec![NavItem {
            name: "Query1".into(),
            kind: "Query".into(),
            m: let_text(&[("Source".into(), source)], "Source"),
            hidden: false,
            error: None,
        }]);
    }
    let listing = super::load_m_with(
        &format!("Table.SelectColumns({source}, {{\"Name\", \"Schema\", \"Item\", \"Kind\"}})"),
        opts,
    )?;
    let text = |name: &str, i: usize| -> String {
        match listing.column(name).and_then(|c| c.values.get(i)) {
            Some(crate::CellValue::Text(t)) => t.clone(),
            _ => String::new(),
        }
    };
    let mut out = Vec::new();
    for i in 0..listing.row_count().min(MAX_ITEMS) {
        let (schema, item) = (text("Schema", i), text("Item", i));
        let step = m_field(&format!("{schema}_{item}"));
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (
                step.clone(),
                format!(
                    "Source{{[Schema={},Item={}]}}[Data]",
                    m_literal(&schema),
                    m_literal(&item)
                ),
            ),
        ];
        out.push(NavItem {
            name: text("Name", i),
            kind: text("Kind", i),
            m: let_text(&steps, &step),
            hidden: false,
            error: None,
        });
    }
    Ok(out)
}

/// The source call of an ODBC connection: `Odbc.DataSource(connection)`, or with a SQL statement
/// `Odbc.Query(connection, query)`.
pub fn odbc_source(connection: &str, query: Option<&str>) -> String {
    match query {
        Some(q) => format!("Odbc.Query({}, {})", m_literal(connection), m_literal(q)),
        None => format!("Odbc.DataSource({})", m_literal(connection)),
    }
}

/// The Navigator of an ODBC connection to a database whose driver BIcraft stands in for
/// (docs/formats/odbc.md): as [`sql_server`]'s, over `Odbc.DataSource(connection)` (the mapped
/// connector's navigation table: `Name`, `Data`, `Schema`, `Item`, `Kind`); with a SQL
/// statement, one item `Query1`, `Odbc.Query(connection, query)`. The listing runs through the
/// connector `opts.connectors` holds.
pub fn odbc(connection: &str, query: Option<&str>, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    database_items(odbc_source(connection, query), query.is_some(), opts)
}

/// The Navigator of an ODBC connection whose node is a tree navigated by `Name` and `Kind`
/// (docs/formats/odbc.md, *Navigation and queries*): `levels` are the kinds of the levels under
/// `Odbc.DataSource(connection)` above its tables and views (`["Database", "Schema"]` for a
/// Snowflake account, `["Database"]` for a ClickHouse server, `["Schema"]` for an Exasol
/// cluster, none for a node that lists its tables), each item named by its path
/// (`database.schema.table`) with one step per level. The listings run through the connector
/// `opts.connectors` holds; the flag says the listing stopped at [`MAX_ITEMS`] items or
/// [`MAX_LISTINGS`] listings.
pub fn odbc_tree(
    connection: &str,
    levels: &[&str],
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    tree_items(odbc_source(connection, None), levels, opts)
}

/// The source call of an OLE DB connection: `OleDb.DataSource(connection)`, or with a SQL
/// statement `OleDb.Query(connection, query)`.
pub fn oledb_source(connection: &str, query: Option<&str>) -> String {
    match query {
        Some(q) => format!("OleDb.Query({}, {})", m_literal(connection), m_literal(q)),
        None => format!("OleDb.DataSource({})", m_literal(connection)),
    }
}

/// The Navigator of an OLE DB connection whose provider BIcraft stands in for
/// (docs/formats/oledb.md): over `OleDb.DataSource(connection)`, a flat list reached by `Schema`
/// and `Item` when `levels` is `None`, else one `{[Name, Kind]}[Data]` step per level as
/// [`odbc_tree`]'s (a SQL Server database: `["Schema"]`, `OleDb.DataSource`'s hierarchical
/// default); with a SQL statement, one item `Query1`, `OleDb.Query(connection, query)`. The
/// listings run through the connector `opts.connectors` holds.
pub fn oledb(
    connection: &str,
    query: Option<&str>,
    levels: Option<&[&str]>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    match (levels, query) {
        (Some(levels), None) => tree_items(oledb_source(connection, None), levels, opts),
        _ => database_items(oledb_source(connection, query), query.is_some(), opts).map(|items| {
            let truncated = items.len() >= MAX_ITEMS;
            (items, truncated)
        }),
    }
}

/// The items under `source` whose levels above the tables are of the kinds `levels`.
fn tree_items(source: String, levels: &[&str], opts: &SourceOptions) -> Result<(Vec<NavItem>, bool), Error> {
    match levels {
        [] => hive_llap(source, opts),
        [level] => level_items(source, level, opts),
        [top, "Schema"] => catalog_items(source, None, Some(top), opts),
        _ => Err(Error::UnsupportedSource(
            "Get data lists an ODBC connection's tables at most two levels deep (a database, then a schema)"
                .into(),
        )),
    }
}

/// The source call of a web resource: `Web.Contents(url)`.
pub fn web_contents(url: &str) -> String {
    format!("Web.Contents({})", m_literal(url))
}

/// The name Get data gives a web resource: the last segment of its path without extension,
/// else its host.
fn url_stem(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let path = rest.split(['?', '#']).next().unwrap_or(rest);
    let (host, path) = path.split_once('/').unwrap_or((path, ""));
    let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    let stem = Path::new(last)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    if !stem.is_empty() {
        stem
    } else if !host.is_empty() {
        host.to_string()
    } else {
        "Query".to_string()
    }
}

/// A URL without its query and its fragment.
fn url_path(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

/// The extension of the last segment of a URL's path.
fn url_extension(url: &str) -> Option<String> {
    let path = url_path(url);
    let last = path.rsplit('/').next()?;
    Path::new(last).extension()?.to_str().map(str::to_string)
}

/// Whether the start of a document that begins with `<` is an HTML page rather than XML.
fn looks_like_html(head: &[u8]) -> bool {
    let low = String::from_utf8_lossy(head).to_ascii_lowercase();
    [
        "<!doctype html",
        "<html",
        "<head",
        "<body",
        "<table",
        "<meta",
        "<title",
    ]
    .iter()
    .any(|t| low.contains(t))
}

/// The tables of an HTML page with at least one row, each `Source = Web.Page(binary)` then
/// `Data<n> = Source{n}[Data]`, named by its caption, else `Table <n>`. A page without such a
/// table is refused.
fn html_drafts(binary: &str, url: &str, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    let source = format!("Web.Page({binary})");
    let listing = super::load_m_with(
        &format!(
            "Table.SelectColumns(Table.AddColumn({source}, \"Rows\", each if [Source] = \"Table\" \
             then Table.RowCount([Data]) else 0), {{\"Caption\", \"Rows\"}})"
        ),
        opts,
    )?;
    let column = |name: &str| {
        listing
            .column(name)
            .map(|c| c.values.as_slice())
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for (n, (caption, rows)) in column("Caption").iter().zip(column("Rows")).enumerate() {
        let has_rows = match rows {
            crate::CellValue::Int(r) => *r > 0,
            crate::CellValue::Real(r) => *r > 0.0,
            _ => false,
        };
        if !has_rows {
            continue;
        }
        let name = match caption {
            crate::CellValue::Text(t) if !t.is_empty() => t.clone(),
            _ => format!("Table {n}"),
        };
        let step = format!("Data{n}");
        out.push(Draft {
            name,
            kind: "Table",
            steps: vec![
                ("Source".to_string(), source.clone()),
                (step, format!("Source{{{n}}}[Data]")),
            ],
            hidden: false,
            left_out: Vec::new(),
            skipped: None,
            cut: None,
        });
    }
    if out.is_empty() {
        return Err(Error::UnsupportedSource(format!(
            "`{url}` is an HTML page with no table that has rows"
        )));
    }
    Ok(out)
}

/// The Navigator of a web resource (Get data › Web, a basic URL; docs/formats/data-sources.md,
/// *Web*): its bytes are read once through `Web.Contents` (the connector `opts.connectors` holds
/// must handle it), then a JSON document lists as a JSON file does
/// (`Json.Document(Web.Contents(…))`) and other text as a delimited text file
/// (`Csv.Document(Web.Contents(…), …)`), and an HTML page as its tables
/// (`Web.Page(Web.Contents(…)){n}[Data]`, [`html_drafts`]). An XML document is refused, and
/// pages are never run as a browser would (no `Web.BrowserContents`). A ZIP archive lists as a file of that
/// kind does ([`archive`]), a workbook, a Parquet or a PDF file as well (told by its first bytes), and a file
/// compressed with gzip as the text, JSON or XML file in it.
pub fn web(url: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Vec<NavItem>, Error> {
    web_list(url, opts, nav).map(|l| l.items)
}

/// The extension of the kind of file that is no text, and no archive of files, a document's first bytes tell:
/// a workbook of either form, a Parquet file, a PDF file.
fn binary_file(head: &[u8]) -> Option<&'static str> {
    const FIRST: [(&[u8], &str); 4] = [
        (b"PK\x03\x04", "xlsx"),
        (&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1], "xls"),
        (b"PAR1", "parquet"),
        (b"%PDF-", "pdf"),
    ];
    let told = FIRST.iter().find(|(first, _)| head.starts_with(first));
    told.map(|(_, ext)| *ext)
}

/// [`web`], with the remarks on what a text file holds.
pub fn web_list(url: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Listed, Error> {
    let (url, opts, nav) = (url.to_string(), opts.clone(), nav.clone());
    super::on_eval_thread(move || {
        let binary = web_contents(&url);
        let (_, v) = value_of(&binary, &opts)?;
        let head = bytes_head(&v, SNIFF_BYTES)?;
        let body = head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&head);
        let first = body.iter().find(|b| !b.is_ascii_whitespace()).copied();
        let name = url_stem(&url);
        let zip = url_extension(&url).is_some_and(|e| e.eq_ignore_ascii_case("zip"));
        if zip || archive::is_archive(&head, &v) {
            let mut left = archive::budget(&opts);
            return archive::list_value(&binary, &v, &name, &mut left, (&opts, &nav));
        }
        if let Some(ext) = binary_file(&head) {
            let (file, given) = (format!("{name}.{ext}"), (&opts, &nav));
            return archive::items_of(&binary, &file, &head, given);
        }
        if crate::gunzip::is_gzip(&head) {
            let bytes = super::lib::misc::binary(&v).map_err(super::flow_error)?;
            let mut head = Vec::new();
            crate::gunzip::Gunzip::new(bytes.as_slice())
                .and_then(|g| {
                    std::io::Read::read_to_end(&mut std::io::Read::take(g, SNIFF_BYTES as u64), &mut head)
                })
                .map_err(|_| Error::UnsupportedSource(format!("`{url}` is a damaged gzip file")))?;
            let (address, name) = (unzipped(url_path(&url)), stem(&name));
            let binary = format!("Binary.Decompress({binary}, Compression.GZip)");
            let drafts = match NavKind::from_extension(address) {
                Some(NavKind::Json) => json_or_lines(&binary, name, &opts)?,
                Some(NavKind::Xml) => xml_drafts(&binary, &head, name, &opts)?,
                _ => {
                    let tab = address.to_ascii_lowercase().ends_with(".tsv");
                    vec![csv_draft(&binary, &head, name, tab, (&opts, &nav))]
                }
            };
            return Ok(finished(drafts, &opts, &nav));
        }
        let drafts = match first {
            Some(b'{' | b'[') => json_drafts(&binary, name, &opts)?,
            Some(b'<') if looks_like_html(body) => html_drafts(&binary, &url, &opts)?,
            Some(b'<') => {
                return Err(Error::UnsupportedSource(format!(
                    "`{url}` is an XML document: the web Navigator reads JSON, delimited text and the \
                     tables of HTML pages (read XML with Xml.Tables(Web.Contents(…)) in a blank query)"
                )));
            }
            None => return Err(Error::UnsupportedSource(format!("`{url}` returned no content"))),
            Some(_) => {
                let tab = url_extension(&url).is_some_and(|e| e.eq_ignore_ascii_case("tsv"));
                vec![csv_draft(&binary, &head, name, tab, (&opts, &nav))]
            }
        };
        Ok(finished(drafts, &opts, &nav))
    })
}

/// The source call of a SharePoint folder: `SharePoint.Files(url, [ApiVersion = 15])`
/// (docs/formats/sharepoint.md).
pub fn sharepoint_files_source(url: &str) -> String {
    format!(
        "SharePoint.Files({}, [ApiVersion = 15])",
        m_literal(url.trim_end_matches('/'))
    )
}

/// The source call of a Hadoop folder: `Hdfs.Files(url)` (Microsoft Learn, *Hdfs.Files*;
/// docs/formats/hdfs.md).
pub fn hdfs_files_source(url: &str) -> String {
    format!("Hdfs.Files({})", m_literal(url.trim_end_matches('/')))
}

/// The Navigator of a Hadoop folder (Get data › Hadoop File (HDFS)): as a local folder's, the
/// folder's file list (`Hdfs.Files`, its loadable columns) and its CSV files appended. The
/// connector `opts.connectors` holds must handle `Hdfs.Files`.
pub fn hdfs_folder(url: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Vec<NavItem>, Error> {
    let (url, opts, nav) = (url.to_string(), opts.clone(), nav.clone());
    super::on_eval_thread(move || {
        folder_items(hdfs_files_source(&url), url_stem(&url), &opts, &nav).map(|l| l.items)
    })
}

/// The source call of a Google Sheets spreadsheet: `GoogleSheets.Contents(url)` (Microsoft Learn,
/// *Google Sheets* connector; docs/formats/google-sheets.md).
pub fn google_sheets_source(url: &str) -> String {
    format!("GoogleSheets.Contents({})", m_literal(url))
}

/// The source call of Google Analytics 4: `GoogleAnalytics.Accounts([Implementation="2.0"])`
/// (Microsoft Learn, *Google Analytics* connector; docs/formats/google-analytics.md).
pub fn google_analytics_source() -> String {
    "GoogleAnalytics.Accounts([Implementation=\"2.0\"])".to_string()
}

/// The query of a Google Analytics property's view: the account and property steps keyed by
/// `Id`, then one `Cube.Transform` step adding each `dimensions` (API name, column name) with
/// `Cube.AddAndExpandDimensionColumn` and each `measures` with `Cube.AddMeasureColumn`; with
/// neither, the property itself (a cube whose view is still empty).
pub fn google_analytics_query(
    account: &str,
    property: &str,
    dimensions: &[(String, String)],
    measures: &[(String, String)],
) -> String {
    // an account and a property may share a number: the property's step is then told apart
    let account_step = m_field(account);
    let property_step = m_field(if property == account { "Property" } else { property });
    let mut steps = vec![
        ("Source".to_string(), google_analytics_source()),
        (
            account_step.clone(),
            format!("Source{{[Id={}]}}[Data]", m_literal(account)),
        ),
        (
            property_step.clone(),
            format!("{account_step}{{[Id={}]}}[Data]", m_literal(property)),
        ),
    ];
    if dimensions.is_empty() && measures.is_empty() {
        return let_text(&steps, &property_step);
    }
    let transforms: Vec<String> = dimensions
        .iter()
        .map(|(id, name)| {
            format!(
                "{{Cube.AddAndExpandDimensionColumn, {id}, {{{id}}}, {{{}}}}}",
                m_literal(name),
                id = m_literal(id)
            )
        })
        .chain(measures.iter().map(|(id, name)| {
            format!(
                "{{Cube.AddMeasureColumn, {}, {}}}",
                m_literal(name),
                m_literal(id)
            )
        }))
        .collect();
    let last = m_field("Added Items");
    steps.push((
        last.clone(),
        format!("Cube.Transform({property_step}, {{{}}})", transforms.join(", ")),
    ));
    let_text(&steps, &last)
}

/// The query of a Smartsheet item (docs/formats/smartsheet.md): `SmartsheetGlobal.Contents(region)`,
/// then one step per navigation level, each `previous{[Id="…"]}[Data]` and named after its item
/// (`path`: names and ids from the root; a name already used by a step gets its id).
pub fn smartsheet_query(region: &str, path: &[(String, String)]) -> String {
    let mut steps = vec![(
        "Source".to_string(),
        format!("SmartsheetGlobal.Contents({})", m_literal(region)),
    )];
    let mut last = "Source".to_string();
    for (name, id) in path {
        let mut step = m_field(if name.is_empty() { id } else { name });
        if steps.iter().any(|(s, _)| *s == step) {
            step = m_field(&format!("{name} ({id})"));
        }
        steps.push((step.clone(), format!("{last}{{[Id={}]}}[Data]", m_literal(id))));
        last = step;
    }
    let_text(&steps, &last)
}

/// The Navigator of a Google Sheets spreadsheet (Get data › Google Sheets): the spreadsheet
/// exported as a workbook and listed as an Excel workbook is, each item
/// `GoogleSheets.Contents(url){[Item, Kind]}[Data]` (headers promoted, types detected). The
/// connector `opts.connectors` holds must handle `GoogleSheets.Contents`.
pub fn google_sheets(url: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Vec<NavItem>, Error> {
    let (url, opts, nav) = (url.to_string(), opts.clone(), nav.clone());
    super::on_eval_thread(move || {
        let drafts = workbook_drafts(google_sheets_source(&url), &opts)?;
        Ok(drafts
            .into_iter()
            .take(MAX_ITEMS)
            .map(|d| finish(d, &opts, &nav))
            .collect())
    })
}

/// The source call of a SharePoint list: `SharePoint.Tables(url, [Implementation = "2.0",
/// ViewMode = "All"])`.
pub fn sharepoint_tables_source(url: &str) -> String {
    format!(
        "SharePoint.Tables({}, [Implementation = \"2.0\", ViewMode = \"All\"])",
        m_literal(url.trim_end_matches('/'))
    )
}

/// The Navigator of a SharePoint folder (Get data › SharePoint folder): as a local folder's, the
/// site's file list (`SharePoint.Files`, its loadable columns) and its CSV files appended. The
/// connector `opts.connectors` holds must handle `SharePoint.Files`.
pub fn sharepoint_folder(url: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Vec<NavItem>, Error> {
    file_list(&sharepoint_files_source(url), &url_stem(url), opts, nav)
}

/// The Navigator of any expression that returns a file list with the columns of `Folder.Files`
/// (`Content`, `Name`, `Extension`, …), such as an Azure Storage container or Data Lake folder:
/// as a local folder's, the list's loadable columns (item `name`, kind `Folder`) and its CSV
/// files appended (kind `Combined`). The connector `opts.connectors` holds must handle the
/// expression's function.
pub fn file_list(
    source: &str,
    name: &str,
    opts: &SourceOptions,
    nav: &NavOptions,
) -> Result<Vec<NavItem>, Error> {
    let (source, name, opts, nav) = (source.to_string(), name.to_string(), opts.clone(), nav.clone());
    super::on_eval_thread(move || folder_items(source, name, &opts, &nav).map(|l| l.items))
}

/// The Navigator of a SharePoint list source (Get data › SharePoint list): one item per list of
/// the site, named by its title, each `Source = SharePoint.Tables(…)` then the step
/// `#"<id>" = Source{[Id = "<id>"]}[Items]`. Nothing is previewed here.
pub fn sharepoint_list(url: &str, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    let source = sharepoint_tables_source(url);
    let listing = super::load_m_with(
        &format!("Table.SelectColumns({source}, {{\"Id\", \"Title\"}})"),
        opts,
    )?;
    let text = |name: &str, i: usize| -> String {
        match listing.column(name).and_then(|c| c.values.get(i)) {
            Some(crate::CellValue::Text(t)) => t.clone(),
            _ => String::new(),
        }
    };
    let mut out = Vec::new();
    for i in 0..listing.row_count().min(MAX_ITEMS) {
        let (id, title) = (text("Id", i), text("Title", i));
        let step = m_field(&id);
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (step.clone(), format!("Source{{[Id={}]}}[Items]", m_literal(&id))),
        ];
        out.push(NavItem {
            name: title,
            kind: "Table".into(),
            m: let_text(&steps, &step),
            hidden: false,
            error: None,
        });
    }
    Ok(out)
}

/// The source call of an OData feed, as Desktop writes it: `OData.Feed(url, null,
/// [Implementation="2.0"])`.
pub fn odata_source(url: &str) -> String {
    format!("OData.Feed({}, null, [Implementation=\"2.0\"])", m_literal(url))
}

/// The source call of a Dataverse environment's Web API through Common Data Service (legacy):
/// `Cds.Entities(url, [ReorderColumns=null, UseFormattedValue=null])`, the options at their
/// defaults (docs/formats/dynamics.md).
pub fn cds_source(url: &str) -> String {
    format!(
        "Cds.Entities({}, [ReorderColumns=null, UseFormattedValue=null])",
        m_literal(url)
    )
}

/// The Navigator of Common Data Service (legacy) (docs/formats/dynamics.md): the environment's
/// entity sets, each with the query `Source = Cds.Entities(…)`, `entities =
/// Source{[Group="entities"]}[Data]` and a step named by the set,
/// `entities{[EntitySetName=…]}[Data]`. The listing runs through the connector `opts.connectors`
/// holds (it must handle `Cds.Entities`).
pub fn cds_entities(url: &str, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    let source = cds_source(url);
    let t = super::load_m_with(
        &format!("Table.SelectColumns({source}{{[Group=\"entities\"]}}[Data], {{\"EntitySetName\"}})"),
        opts,
    )?;
    let mut out = Vec::new();
    for i in 0..t.row_count().min(MAX_ITEMS) {
        let Some(crate::CellValue::Text(set)) = t.column("EntitySetName").and_then(|c| c.values.get(i))
        else {
            continue;
        };
        let mut step = m_field(set);
        if step == "Source" || step == "entities" {
            step = m_field(&format!("{set}_table"));
        }
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (
                "entities".to_string(),
                "Source{[Group=\"entities\"]}[Data]".to_string(),
            ),
            (
                step.clone(),
                format!("entities{{[EntitySetName={}]}}[Data]", m_literal(set)),
            ),
        ];
        out.push(NavItem {
            name: set.clone(),
            kind: "Table".into(),
            m: let_text(&steps, &step),
            hidden: false,
            error: None,
        });
    }
    Ok(out)
}

/// The source call of Business Central online's API: `Dynamics365BusinessCentral.
/// ApiContentsWithOptions(environment, company, null, [UseReadOnlyReplica = null])` (no company:
/// `null`, docs/formats/dynamics.md).
pub fn business_central_source(environment: &str, company: Option<&str>) -> String {
    format!(
        "Dynamics365BusinessCentral.ApiContentsWithOptions({}, {}, null, [UseReadOnlyReplica = null])",
        m_literal(environment),
        company.map_or_else(|| "null".to_string(), m_literal)
    )
}

/// The Navigator of a Business Central environment (docs/formats/dynamics.md): the entity sets of
/// the standard API route (`v2.0`) of each company (of `company` alone when given; name
/// `company.set`), each with the query `Source = Dynamics365BusinessCentral.
/// ApiContentsWithOptions(…)`, a step named by the company (`Source{[Name=…]}[Data]`, without
/// `company`), one named by the route (`{[Name="v2.0"]}[Data]`) and one named
/// `<set>_table` (`{[Name=…,Signature="table"]}[Data]`). The listings (the companies, then one
/// per company, at most [`MAX_LISTINGS`]) run through the connector `opts.connectors` holds; the
/// flag says the listing stopped at [`MAX_ITEMS`] items or [`MAX_LISTINGS`] listings.
pub fn business_central(
    environment: &str,
    company: Option<&str>,
    opts: &SourceOptions,
) -> Result<(Vec<NavItem>, bool), Error> {
    let source = business_central_source(environment, company);
    let names = |expr: &str| -> Result<Vec<String>, Error> {
        let t = super::load_m_with(&format!("Table.SelectColumns({expr}, {{\"Name\"}})"), opts)?;
        Ok((0..t.row_count())
            .filter_map(|i| match t.column("Name").and_then(|c| c.values.get(i)) {
                Some(crate::CellValue::Text(s)) => Some(s.clone()),
                _ => None,
            })
            .collect())
    };
    let companies: Vec<Option<String>> = match company {
        Some(_) => vec![None],
        None => names(&source)?.into_iter().map(Some).collect(),
    };
    let mut out = Vec::new();
    for (i, c) in companies.iter().enumerate() {
        if i + 1 >= MAX_LISTINGS {
            return Ok((out, true));
        }
        let mut steps = vec![("Source".to_string(), source.clone())];
        let mut at = "Source".to_string();
        if let Some(c) = c {
            let step = match m_field(c) {
                s if s == "Source" => m_field(&format!("{c}_Company")),
                s => s,
            };
            steps.push((step.clone(), format!("Source{{[Name={}]}}[Data]", m_literal(c))));
            at = step;
        }
        let route = match m_field("v2.0") {
            s if s == at => m_field("v2.0_Route"),
            s => s,
        };
        steps.push((route.clone(), format!("{at}{{[Name=\"v2.0\"]}}[Data]")));
        for set in names(&nav_expr(&steps))? {
            if out.len() >= MAX_ITEMS {
                return Ok((out, true));
            }
            let leaf = m_field(&format!("{set}_table"));
            let mut item = steps.clone();
            item.push((
                leaf.clone(),
                format!("{route}{{[Name={},Signature=\"table\"]}}[Data]", m_literal(&set)),
            ));
            out.push(NavItem {
                name: match (c.as_deref(), company) {
                    (Some(c), _) | (None, Some(c)) => format!("{c}.{set}"),
                    (None, None) => set.clone(),
                },
                kind: "Table".into(),
                m: let_text(&item, &leaf),
                hidden: false,
                error: None,
            });
        }
    }
    Ok((out, false))
}

/// The source call of Dynamics NAV or Business Central on premises: `DynamicsNav.Contents(url,
/// company)` (docs/formats/dynamics.md).
pub fn dynamics_nav_source(url: &str, company: &str) -> String {
    format!("DynamicsNav.Contents({}, {})", m_literal(url), m_literal(company))
}

/// The Navigator of a Dynamics NAV server instance (docs/formats/dynamics.md): the company's
/// OData web services, each with the query `Source = DynamicsNav.Contents(url, company)` and a
/// step named `<service>_table`, `Source{[Name=…,Signature="table"]}[Data]`. The listing runs
/// through the connector `opts.connectors` holds (it must handle `DynamicsNav.Contents`).
pub fn dynamics_nav(url: &str, company: &str, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    web_services(dynamics_nav_source(url, company), opts)
}

/// The source call of Business Central on premises' own connector:
/// `Dynamics365BusinessCentralOnPremises.Contents(url, company)` (docs/formats/dynamics.md).
pub fn bc_on_premises_source(url: &str, company: &str) -> String {
    format!(
        "Dynamics365BusinessCentralOnPremises.Contents({}, {})",
        m_literal(url),
        m_literal(company)
    )
}

/// The Navigator of a Business Central on-premises server instance, as [`dynamics_nav`]'s over
/// `Dynamics365BusinessCentralOnPremises.Contents(url, company)` (the connector must handle it).
pub fn bc_on_premises(url: &str, company: &str, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    web_services(bc_on_premises_source(url, company), opts)
}

/// The source call of the Intune Data Warehouse (v2): `IntuneV2.Contents(url)`, with
/// `[maxHistoryDays = n]` when given (docs/formats/intune.md).
pub fn intune_source(url: &str, max_history_days: Option<u32>) -> String {
    match max_history_days {
        Some(n) => format!("IntuneV2.Contents({}, [maxHistoryDays = {n}])", m_literal(url)),
        None => format!("IntuneV2.Contents({})", m_literal(url)),
    }
}

/// The Navigator of the Intune Data Warehouse (v2) (docs/formats/intune.md): the feed's entity
/// collections, each with the query `Source = IntuneV2.Contents(…)` and a step named
/// `<collection>_table`, `Source{[Name=…,Signature="table"]}[Data]`. The listing runs through
/// the connector `opts.connectors` holds (it must handle `IntuneV2.Contents`).
pub fn intune(url: &str, max_history_days: Option<u32>, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    web_services(intune_source(url, max_history_days), opts)
}

/// The source call of Cognite Data Fusion (OData): `Cognite.Contents(project)`, with the CDF API
/// URL `environment` when given (docs/formats/cognite.md).
pub fn cognite_source(project: &str, environment: Option<&str>) -> String {
    match environment {
        Some(e) => format!("Cognite.Contents({}, {})", m_literal(project), m_literal(e)),
        None => format!("Cognite.Contents({})", m_literal(project)),
    }
}

/// The Navigator of a Cognite Data Fusion OData service (docs/formats/cognite.md): its entity
/// sets, each with the query `Source = Cognite.Contents(…)` and a step named `<set>_table`,
/// `Source{[Name=…,Signature="table"]}[Data]`. The listing runs through the connector
/// `opts.connectors` holds (it must handle `Cognite.Contents`).
pub fn cognite(
    project: &str,
    environment: Option<&str>,
    opts: &SourceOptions,
) -> Result<Vec<NavItem>, Error> {
    web_services(cognite_source(project, environment), opts)
}

/// The source call of Microsoft Outlook Calendar: `MicrosoftGraphCalendar.Contents()`, with an
/// options record naming what differs from Learn's defaults (`HierarchicalNavigation = false`,
/// `ColumnView = "All"`; docs/formats/outlook.md).
pub fn outlook_calendar_source(hierarchical: bool, all_columns: bool) -> String {
    let mut fields = Vec::new();
    if !hierarchical {
        fields.push("HierarchicalNavigation = false");
    }
    if all_columns {
        fields.push("ColumnView = \"All\"");
    }
    if fields.is_empty() {
        "MicrosoftGraphCalendar.Contents()".to_string()
    } else {
        format!("MicrosoftGraphCalendar.Contents([{}])", fields.join(", "))
    }
}

/// The Navigator of Microsoft Outlook Calendar (docs/formats/outlook.md): with `hierarchical`,
/// the signed-in user's calendars, each with the query `Source = MicrosoftGraphCalendar.
/// Contents(…)` and a step named by the calendar, `Source{[Name=…]}[Data]` (its events), the
/// listing run through the connector `opts.connectors` holds; without it, one item, `Events`,
/// whose query is the call itself (nothing is read here).
pub fn outlook_calendar(
    hierarchical: bool,
    all_columns: bool,
    opts: &SourceOptions,
) -> Result<Vec<NavItem>, Error> {
    let source = outlook_calendar_source(hierarchical, all_columns);
    if !hierarchical {
        return Ok(vec![NavItem {
            name: "Events".into(),
            kind: "Table".into(),
            m: let_text(&[("Source".to_string(), source)], "Source"),
            hidden: false,
            error: None,
        }]);
    }
    let t = super::load_m_with(&format!("Table.SelectColumns({source}, {{\"Name\"}})"), opts)?;
    let mut out = Vec::new();
    for i in 0..t.row_count().min(MAX_ITEMS) {
        let Some(crate::CellValue::Text(name)) = t.column("Name").and_then(|c| c.values.get(i)) else {
            continue;
        };
        let step = match m_field(name) {
            s if s == "Source" => m_field(&format!("{name}_Calendar")),
            s => s,
        };
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (
                step.clone(),
                format!("Source{{[Name={}]}}[Data]", m_literal(name)),
            ),
        ];
        out.push(NavItem {
            name: name.clone(),
            kind: "Table".into(),
            m: let_text(&steps, &step),
            hidden: false,
            error: None,
        });
    }
    Ok(out)
}

/// The web services the navigation table `source` lists, each a `<service>_table` step.
fn web_services(source: String, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    let t = super::load_m_with(&format!("Table.SelectColumns({source}, {{\"Name\"}})"), opts)?;
    let mut out = Vec::new();
    for i in 0..t.row_count().min(MAX_ITEMS) {
        let Some(crate::CellValue::Text(name)) = t.column("Name").and_then(|c| c.values.get(i)) else {
            continue;
        };
        let step = m_field(&format!("{name}_table"));
        let steps = vec![
            ("Source".to_string(), source.clone()),
            (
                step.clone(),
                format!("Source{{[Name={},Signature=\"table\"]}}[Data]", m_literal(name)),
            ),
        ];
        out.push(NavItem {
            name: name.clone(),
            kind: "Table".into(),
            m: let_text(&steps, &step),
            hidden: false,
            error: None,
        });
    }
    Ok(out)
}

/// `steps` as one expression: a `let` ending at the last step.
fn nav_expr(steps: &[(String, String)]) -> String {
    let last = steps.last().map(|(n, _)| n.as_str()).unwrap_or("Source");
    let_text(steps, last)
}

/// The fields of the record `steps` end at that a table of a model can hold: not its nested
/// records, tables and lists.
fn singleton_fields(steps: &[(String, String)], opts: &SourceOptions) -> Result<Vec<String>, Error> {
    let record = nav_expr(steps);
    let t = super::load_m_with(
        &format!(
            "let R = {record}, N = List.Select(Record.FieldNames(R), (n) => let v = Record.Field(R, n) in \
             not (v is record or v is table or v is list or v is binary)) in \
             Table.FromColumns({{N}}, {{\"Field\"}})"
        ),
        opts,
    )?;
    let fields: Vec<String> = t
        .column("Field")
        .into_iter()
        .flat_map(|c| &c.values)
        .filter_map(|v| match v {
            crate::CellValue::Text(t) => Some(t.clone()),
            _ => None,
        })
        .collect();
    if fields.is_empty() {
        return Err(Error::UnsupportedSource(
            "the singleton has no field a table can hold".into(),
        ));
    }
    Ok(fields)
}

/// The Navigator of an OData feed (docs/formats/odata.md, *Navigation*): the service's entity
/// sets and singletons (not its functions), each with the query `Source = OData.Feed(…)`, then the
/// `{[Name = …, Signature = "table"]}[Data]` step named `name_table`; a singleton's goes on with
/// a table of one row; a feed that is an entity
/// set itself is one item whose query is the source call. The listing runs through the connector
/// `opts.connectors` holds (it must handle `OData.Feed`); nothing is previewed
/// here, but a singleton is read for the names of its fields.
pub fn odata(url: &str, opts: &SourceOptions) -> Result<Vec<NavItem>, Error> {
    let source = odata_source(url);
    let names = super::load_m_with(
        &format!("Table.FromColumns({{Table.ColumnNames({source})}}, {{\"Column\"}})"),
        opts,
    )?;
    let names: Vec<&str> = names
        .column("Column")
        .map(|c| {
            c.values
                .iter()
                .filter_map(|v| match v {
                    crate::CellValue::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let is_nav = ["Name", "Data", "Signature"].iter().all(|c| names.contains(c));
    if !is_nav {
        return Ok(vec![NavItem {
            name: url_stem(url),
            kind: "Table".into(),
            m: let_text(&[("Source".into(), source)], "Source"),
            hidden: false,
            error: None,
        }]);
    }
    // a function (`Signature` its type) is reached in M
    let listing = super::load_m_with(
        &format!(
            "Table.SelectRows(Table.SelectColumns({source}, {{\"Name\", \"Signature\", \"Kind\"}}), \
             each [Signature] = \"table\" or [Signature] = \"record\")"
        ),
        opts,
    )?;
    let text = |name: &str, i: usize| -> String {
        match listing.column(name).and_then(|c| c.values.get(i)) {
            Some(crate::CellValue::Text(t)) => t.clone(),
            _ => String::new(),
        }
    };
    let mut out = Vec::new();
    for i in 0..listing.row_count().min(MAX_ITEMS) {
        let (name, signature) = (text("Name", i), text("Signature", i));
        let mut step = m_field(&format!("{name}_{signature}"));
        let mut steps = vec![
            ("Source".to_string(), source.clone()),
            (
                step.clone(),
                format!(
                    "Source{{[Name={},Signature={}]}}[Data]",
                    m_literal(&name),
                    m_literal(&signature)
                ),
            ),
        ];
        let mut error = None;
        if signature == "record" {
            match singleton_fields(&steps, opts) {
                Ok(fields) => {
                    let record = std::mem::replace(&mut step, m_field(&format!("{name}_table")));
                    steps.push((
                        step.clone(),
                        format!(
                            "Table.FromRecords({{Record.SelectFields({record}, {{{}}})}})",
                            fields.iter().map(|f| m_literal(f)).collect::<Vec<_>>().join(", ")
                        ),
                    ));
                }
                Err(e) => error = Some(e.to_string()),
            }
        }
        out.push(NavItem {
            name,
            kind: text("Kind", i),
            m: let_text(&steps, &step),
            hidden: false,
            error,
        });
    }
    Ok(out)
}
