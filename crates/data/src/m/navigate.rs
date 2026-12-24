//! The Navigator of Get data: what a local source holds (the sheets and tables of a workbook, a
//! text file, the lists of a JSON file, the tables of an XML document, a Parquet file, the files of
//! a folder, the tables and saved queries of an Access database, the pages and tables of a PDF file) and the M query that loads each item, in the shapes Power BI Desktop writes for them (docs/formats/data-sources.md,
//! *Navigator*).
//!
//! Each query reads the source with the file functions of the evaluator (so only under
//! [`SourceOptions::file_roots`]), promotes the first row to headers when it looks like one, and
//! ends with a `Table.TransformColumnTypes` step whose types are detected from the first
//! [`super::entered::DETECT_ROWS`] rows, as Power Query's type detection does. An item whose
//! query does not load (a nested JSON value, a cell the evaluator cannot read) keeps its query
//! and says why in [`NavItem::error`].

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use super::entered::{self, EnteredType, m_field, m_literal};
use super::eval::Interp;
use super::value::{Flow, Table, Value};
use crate::value::{self as cv, Culture};
use crate::{Error, SourceOptions, TableData};

/// Most items a source lists.
pub const MAX_ITEMS: usize = 1_000;
/// Bytes of a text file read to find its delimiter and encoding.
const SNIFF_BYTES: usize = 64 * 1024;

/// What kind of source a path is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKind {
    /// An Excel workbook (`.xlsx`, `.xlsm`).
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
}

impl NavKind {
    pub const ALL: [NavKind; 10] = [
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
    ];

    /// The name in commands (`excel`, `csv`, `json`, `folder`, `parquet`, `xml`, `access`,
    /// `sqlite`, `duckdb`, `pdf`).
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
            _ => return None,
        })
    }

    /// The kind a file's extension says (`None`: an extension no kind reads).
    pub fn from_extension(path: &str) -> Option<Self> {
        let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "xlsx" | "xlsm" => NavKind::Excel,
            "csv" | "tsv" | "txt" | "prn" => NavKind::Csv,
            "json" => NavKind::Json,
            "parquet" => NavKind::Parquet,
            "xml" => NavKind::Xml,
            "accdb" | "mdb" => NavKind::Access,
            "db" | "sqlite" | "sqlite3" | "db3" => NavKind::Sqlite,
            "duckdb" | "ddb" => NavKind::DuckDb,
            "pdf" => NavKind::Pdf,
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
    /// Skip type detection: the queries end at the headers.
    pub no_types: bool,
}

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
}

/// The items of the source at `path` (a file, or a folder for [`NavKind::Folder`]); file access
/// only under `opts.file_roots`. Runs on the evaluator's own thread.
pub fn navigate(
    kind: NavKind,
    path: &str,
    opts: &SourceOptions,
    nav: &NavOptions,
) -> Result<Vec<NavItem>, Error> {
    let (path, opts, nav) = (path.to_string(), opts.clone(), nav.clone());
    super::on_eval_thread(move || run(kind, &path, &opts, &nav))
}

fn run(kind: NavKind, path: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Vec<NavItem>, Error> {
    let culture = Culture::from_name(opts.culture.as_deref().unwrap_or("en-US"));
    let drafts = match kind {
        NavKind::Excel => excel(path, opts)?,
        NavKind::Csv => vec![csv(path, opts, nav)?],
        NavKind::Json => json(path, opts)?,
        NavKind::Folder => folder(path, opts, nav)?,
        NavKind::Xml => xml(path, opts)?,
        NavKind::Pdf => pdf(path, opts)?,
        NavKind::Access => {
            // the file types its columns: no detected-type step
            let typed = NavOptions {
                no_types: true,
                ..nav.clone()
            };
            return Ok(access(path, opts)?
                .into_iter()
                .take(MAX_ITEMS)
                .map(|d| finish(d, opts, &typed, culture))
                .collect());
        }
        NavKind::Sqlite => {
            // the declared columns type it: no detected-type step
            let typed = NavOptions {
                no_types: true,
                ..nav.clone()
            };
            return Ok(sqlite(path, opts)?
                .into_iter()
                .take(MAX_ITEMS)
                .map(|d| finish(d, opts, &typed, culture))
                .collect());
        }
        NavKind::DuckDb => {
            // the file types its columns: no detected-type step
            let typed = NavOptions {
                no_types: true,
                ..nav.clone()
            };
            return Ok(duckdb(path, opts)?
                .into_iter()
                .take(MAX_ITEMS)
                .map(|d| finish(d, opts, &typed, culture))
                .collect());
        }
        NavKind::Parquet => {
            // the file types its columns: no detected-type step
            let draft = Draft {
                name: stem(path),
                kind: "File",
                steps: vec![("Source".into(), format!("Parquet.Document({})", contents(path)))],
                hidden: false,
            };
            let typed = NavOptions {
                no_types: true,
                ..nav.clone()
            };
            return Ok(vec![finish(draft, opts, &typed, culture)]);
        }
    };
    Ok(drafts
        .into_iter()
        .take(MAX_ITEMS)
        .map(|d| finish(d, opts, nav, culture))
        .collect())
}

/// Evaluates `expr` to a value (no shared queries).
fn value_of(expr: &str, opts: &SourceOptions) -> Result<(Interp, Value), Error> {
    value_with_hint(expr, opts, None)
}

/// [`value_of`], the first source call only looking at its first `hint` rows
/// ([`Interp::row_hint`], [`Interp::peek_rows`]).
fn value_with_hint(expr: &str, opts: &SourceOptions, hint: Option<usize>) -> Result<(Interp, Value), Error> {
    let e = super::parser::parse(expr, &opts.limits)?;
    let mut interp = Interp::new(opts, Vec::new());
    interp.row_hint = hint;
    interp.peek_rows = hint.is_some();
    match interp.eval(&e, &None) {
        Ok(v) => Ok((interp, v)),
        Err(Flow::Fatal(e)) => Err(e),
        Err(Flow::Err(e)) => Err(Error::Evaluation {
            reason: e.reason.clone(),
            message: e.message.clone(),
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

/// The item's query with its type step (when types are detected and the query loads).
fn finish(d: Draft, opts: &SourceOptions, nav: &NavOptions, culture: Culture) -> NavItem {
    let last = d.steps.last().map(|(n, _)| n.clone()).unwrap_or_default();
    let plain = let_text(&d.steps, &last);
    let head = |steps: &[(String, String)], last: &str| {
        let mut s = steps.to_vec();
        s.push((
            "__bicraft_head".into(),
            format!("Table.FirstN({last}, {})", entered::DETECT_ROWS),
        ));
        let_text(&s, "__bicraft_head")
    };
    let mut item = NavItem {
        name: d.name,
        kind: d.kind.to_string(),
        m: plain,
        hidden: d.hidden,
        error: None,
    };
    let data: TableData = match super::evaluate(&head(&d.steps, &last), opts) {
        Ok(data) => data,
        Err(e) => {
            item.error = Some(e.to_string());
            return item;
        }
    };
    if nav.no_types {
        return item;
    }
    let mut columns = Vec::with_capacity(data.columns().len());
    for (i, c) in data.columns().iter().enumerate() {
        let ty = entered::infer_column(c.data_type, data.date_kind(i), &c.values, culture)
            .unwrap_or(EnteredType::Text);
        columns.push((c.name.clone(), ty));
    }
    if columns.is_empty() {
        return item;
    }
    let mut steps = d.steps;
    steps.push((
        "#\"Changed Type\"".into(),
        format!(
            "Table.TransformColumnTypes({last},{})",
            entered::type_list(&columns)
        ),
    ));
    // the detected types must read the first rows; else the query stays untyped
    if super::evaluate(&head(&steps, "#\"Changed Type\""), opts).is_ok() {
        item.m = let_text(&steps, "#\"Changed Type\"");
    }
    item
}

fn contents(path: &str) -> String {
    format!("File.Contents({})", m_literal(path))
}

/// Whether a first row reads as headers: some text, and no number among its values.
fn header_row<'a>(cells: impl IntoIterator<Item = Option<&'a str>>) -> bool {
    let mut any = false;
    for c in cells {
        match c {
            Some(t) if !t.trim().is_empty() => {
                if cv::parse_double(t.trim(), '.').is_some() || cv::parse_double(t.trim(), ',').is_some() {
                    return false;
                }
                any = true;
            }
            Some(_) => {}
            None => return false,
        }
    }
    any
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
    workbook_drafts(format!("Excel.Workbook({}, null, true)", contents(path)), opts)
}

/// The items of the workbook `source` (an M expression whose value is `Excel.Workbook`'s
/// navigation table): its sheets, tables and named ranges, each `Source{[Item, Kind]}[Data]`, a
/// sheet's first row promoted when it reads as headers.
fn workbook_drafts(source: String, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    // two rows of each sheet tell whether its first row holds headers: the rest is not read
    let (_, v) = value_with_hint(&source, opts, Some(2))?;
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
        // a sheet's first row is its headers when it reads as one (a table has its own)
        if kind == "Sheet"
            && let Some(Value::Table(data)) = row.get(cd)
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
            name: item,
            kind,
            steps,
            hidden,
        });
    }
    Ok(out)
}

/// The source call of a PDF file, as the Navigator writes it (docs/formats/pdf.md).
pub fn pdf_source(path: &str) -> String {
    format!("Pdf.Tables({}, [Implementation=\"1.3\"])", contents(path))
}

/// The pages (`Page`) and the tables found in them (`Table`) of a PDF file, each
/// `Source{[Id=…]}[Data]` in a step named after its id, its first row promoted when it reads as
/// headers (docs/formats/pdf.md).
fn pdf(path: &str, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    let source = pdf_source(path);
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
    format!(
        "Access.Database({}, [CreateNavigationProperties=true])",
        contents(path)
    )
}

/// The tables (`Table`) and saved queries (`View`) of an Access database, each with the
/// navigation step `Source{[Schema="",Item=…]}[Data]` named `_item` (the `schema_item` step of
/// the other database Navigators, Access having no schemas). Only the catalog is read here:
/// `Access.Database` reads a table when its `Data` is used, so each item's preview reads its own.
fn access(path: &str, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    let source = access_source(path);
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
        });
    }
    Ok(out)
}

/// The ODBC connection string of a SQLite database file, as BIcraft's Get data writes it: the
/// first of [`super::sources::SQLITE_DRIVERS`] and the path (in braces when it holds `;`, `{` or
/// `}`, a `}` doubled).
pub fn sqlite_connection(path: &str) -> String {
    let driver = super::sources::SQLITE_DRIVERS
        .first()
        .copied()
        .unwrap_or("SQLite3 ODBC Driver");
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
        });
    }
    Ok(out)
}

/// The ODBC connection string of a DuckDB database file, as BIcraft's Get data writes it: the
/// first of [`super::sources::DUCKDB_DRIVERS`] and the path (in braces when it holds `;`, `{` or
/// `}`, a `}` doubled).
pub fn duckdb_connection(path: &str) -> String {
    let driver = super::sources::DUCKDB_DRIVERS
        .first()
        .copied()
        .unwrap_or("DuckDB Driver");
    let database = if path.contains([';', '{', '}']) || path != path.trim() {
        format!("{{{}}}", path.replace('}', "}}"))
    } else {
        path.to_string()
    };
    format!("driver={{{driver}}};database={database}")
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
        });
    }
    Ok(out)
}

/// The start of a file's bytes (at most [`SNIFF_BYTES`]).
fn head_bytes(path: &str, opts: &SourceOptions) -> Result<Vec<u8>, Error> {
    let (_, v) = value_of(&contents(path), opts)?;
    bytes_head(&v)
}

fn bytes_head(v: &Value) -> Result<Vec<u8>, Error> {
    let flow = |f: Flow| match f {
        Flow::Fatal(e) => e,
        Flow::Err(e) => Error::Evaluation {
            reason: e.reason.clone(),
            message: e.message.clone(),
        },
    };
    // a file is read only as far as the sniffed bytes
    if let Value::Binary(bin) = v {
        let (head, _) = bin.head(SNIFF_BYTES).map_err(flow)?;
        return Ok(head.to_vec());
    }
    let b = super::lib::misc::binary(v).map_err(flow)?;
    Ok(b.get(..b.len().min(SNIFF_BYTES)).unwrap_or_default().to_vec())
}

/// The delimiter of a first line: the most frequent of comma, semicolon, tab and pipe outside
/// quotes (comma when none is there).
fn sniff_delimiter(head: &str) -> char {
    let line = head.lines().next().unwrap_or("");
    let mut counts = [(',', 0usize), (';', 0), ('\t', 0), ('|', 0)];
    let mut quoted = false;
    for c in line.chars() {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted && let Some(e) = counts.iter_mut().find(|(d, _)| *d == c) {
            e.1 += 1;
        }
    }
    counts
        .iter()
        .filter(|(_, n)| *n > 0)
        .max_by_key(|(_, n)| *n)
        .map_or(',', |(d, _)| *d)
}

/// The code page of a text file: UTF-8 when its start decodes as UTF-8 (a character cut at the
/// end aside), else Windows-1252.
fn encoding(head: &[u8]) -> u32 {
    match std::str::from_utf8(head) {
        Ok(_) => 65001,
        Err(e) if e.error_len().is_none() => 65001,
        Err(_) => 1252,
    }
}

fn csv_options(delimiter: char, code_page: u32) -> String {
    format!(
        "[Delimiter={}, Encoding={code_page}, QuoteStyle=QuoteStyle.Csv]",
        m_literal(&delimiter.to_string())
    )
}

/// Whether the first line of delimited text reads as headers.
fn csv_header(head: &str, delimiter: char) -> bool {
    let line = head.lines().next().unwrap_or("");
    let fields: Vec<&str> = line
        .split(delimiter)
        .map(|f| f.trim().trim_matches('"'))
        .collect();
    header_row(fields.into_iter().map(Some)) && head.lines().nth(1).is_some()
}

fn stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Query")
        .to_string()
}

fn csv(path: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Draft, Error> {
    let head = head_bytes(path, opts)?;
    let tab = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("tsv"));
    Ok(csv_draft(&contents(path), &head, stem(path), tab, nav))
}

/// A text source read by `Csv.Document(binary, …)`, from the start of its bytes.
fn csv_draft(binary: &str, head: &[u8], name: String, tab: bool, nav: &NavOptions) -> Draft {
    let code_page = encoding(head);
    let text = String::from_utf8_lossy(head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(head)).into_owned();
    let delimiter = nav
        .delimiter
        .unwrap_or_else(|| if tab { '\t' } else { sniff_delimiter(&text) });
    let mut steps = vec![(
        "Source".to_string(),
        format!("Csv.Document({binary},{})", csv_options(delimiter, code_page)),
    )];
    if csv_header(&text, delimiter) {
        promoted(&mut steps);
    }
    Draft {
        name,
        kind: "File",
        steps,
        hidden: false,
    }
}

/// The steps turning a JSON list into a table: records become rows, other values one column.
fn list_table(list: &[Value], from: &str) -> (String, String) {
    if !list.is_empty() && list.iter().all(|v| matches!(v, Value::Record(_))) {
        (
            "#\"Converted to Table\"".into(),
            format!("Table.FromRecords({from})"),
        )
    } else {
        (
            "#\"Converted to Table\"".into(),
            format!("Table.FromList({from}, Splitter.SplitByNothing(), {{\"Value\"}})"),
        )
    }
}

fn json(path: &str, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    json_drafts(&contents(path), stem(path), opts)
}

/// The items of a JSON document read by `Json.Document(binary)`.
fn json_drafts(binary: &str, name: String, opts: &SourceOptions) -> Result<Vec<Draft>, Error> {
    let source = format!("Json.Document({binary})");
    let (_, v) = value_of(&source, opts)?;
    let base = ("Source".to_string(), source);
    let mut out = Vec::new();
    match v {
        Value::List(list) => {
            out.push(Draft {
                name,
                kind: "List",
                steps: vec![base, list_table(&list, "Source")],
                hidden: false,
            });
        }
        Value::Record(r) => {
            out.push(Draft {
                name: name.clone(),
                kind: "Record",
                steps: vec![
                    base.clone(),
                    ("#\"Converted to Table\"".into(), "Record.ToTable(Source)".into()),
                ],
                hidden: false,
            });
            for (field, value) in r.names.iter().zip(&r.values).take(MAX_ITEMS) {
                let access = format!("Source[{}]", m_field(field));
                let steps = match value {
                    Value::List(list) => vec![
                        base.clone(),
                        (m_field(field), access),
                        list_table(list, &m_field(field)),
                    ],
                    Value::Record(_) => vec![
                        base.clone(),
                        (m_field(field), access),
                        (
                            "#\"Converted to Table\"".into(),
                            format!("Record.ToTable({})", m_field(field)),
                        ),
                    ],
                    _ => continue,
                };
                out.push(Draft {
                    name: field.to_string(),
                    kind: if matches!(value, Value::List(_)) {
                        "List"
                    } else {
                        "Record"
                    },
                    steps,
                    hidden: false,
                });
            }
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
    let source = format!("Xml.Tables({})", contents(path));
    let (_, v) = value_of(&source, opts)?;
    let Value::Table(root) = v else {
        return Err(Error::UnsupportedSource(
            "the XML document did not read as a table".into(),
        ));
    };
    let name = xml_root_name(path, opts).unwrap_or_else(|| stem(path));
    let mut out = Vec::new();
    xml_items(&[&root], name, vec![("Source".to_string(), source)], &mut out, 0);
    Ok(out)
}

/// The local name of a document's root element, read from the start of its bytes (`None` when
/// it is not there, e.g. a UTF-16 document).
fn xml_root_name(path: &str, opts: &SourceOptions) -> Option<String> {
    let head = head_bytes(path, opts).ok()?;
    let text = String::from_utf8_lossy(head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&head)).into_owned();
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

fn folder(path: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Vec<Draft>, Error> {
    let source = format!("Folder.Files({})", m_literal(path));
    let name = Path::new(path.trim_end_matches(['/', '\\']))
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Folder")
        .to_string();
    folder_drafts(source, name, opts, nav)
}

/// The items of a file list (`Folder.Files`, `SharePoint.Files`): the list's loadable columns,
/// and its CSV files appended, read as the first one is.
fn folder_drafts(
    source: String,
    name: String,
    opts: &SourceOptions,
    nav: &NavOptions,
) -> Result<Vec<Draft>, Error> {
    let (mut interp, v) = value_of(&source, opts)?;
    let v = match v {
        Value::Remote(r) => match super::remote::force(&mut interp, &r) {
            Ok(t) => Value::Table(t),
            Err(Flow::Fatal(e)) => return Err(e),
            Err(Flow::Err(e)) => {
                return Err(Error::Evaluation {
                    reason: e.reason.clone(),
                    message: e.message.clone(),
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
    }];
    // the text files appended, read as the first one is
    let (Some(ce), Some(cc)) = (t.index("Extension"), t.index("Content")) else {
        return Ok(out);
    };
    let first = t.rows.iter().find(|r| {
        r.get(ce)
            .and_then(text_of)
            .is_some_and(|e| e.eq_ignore_ascii_case(".csv"))
    });
    if let Some(row) = first
        && let Some(content) = row.get(cc)
    {
        let head = bytes_head(content)?;
        let text =
            String::from_utf8_lossy(head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&head)).into_owned();
        let delimiter = nav.delimiter.unwrap_or_else(|| sniff_delimiter(&text));
        let doc = format!("Csv.Document(_, {})", csv_options(delimiter, encoding(&head)));
        let each = if csv_header(&text, delimiter) {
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
        });
    }
    Ok(out)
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

/// The Navigator of an IBM Informix database (docs/formats/db2.md, *Informix*): as [`db2`]'s,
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
    let source = kusto_source(cluster, database);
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

/// The extension of the last segment of a URL's path.
fn url_extension(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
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
/// pages are never run as a browser would (no `Web.BrowserContents`).
pub fn web(url: &str, opts: &SourceOptions, nav: &NavOptions) -> Result<Vec<NavItem>, Error> {
    let (url, opts, nav) = (url.to_string(), opts.clone(), nav.clone());
    super::on_eval_thread(move || {
        let culture = Culture::from_name(opts.culture.as_deref().unwrap_or("en-US"));
        let binary = web_contents(&url);
        let (_, v) = value_of(&binary, &opts)?;
        let head = bytes_head(&v)?;
        let body = head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&head);
        let first = body.iter().find(|b| !b.is_ascii_whitespace()).copied();
        let name = url_stem(&url);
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
                vec![csv_draft(&binary, &head, name, tab, &nav)]
            }
        };
        Ok(drafts
            .into_iter()
            .take(MAX_ITEMS)
            .map(|d| finish(d, &opts, &nav, culture))
            .collect())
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
        let culture = Culture::from_name(opts.culture.as_deref().unwrap_or("en-US"));
        let drafts = folder_drafts(hdfs_files_source(&url), url_stem(&url), &opts, &nav)?;
        Ok(drafts
            .into_iter()
            .take(MAX_ITEMS)
            .map(|d| finish(d, &opts, &nav, culture))
            .collect())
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
        let culture = Culture::from_name(opts.culture.as_deref().unwrap_or("en-US"));
        let drafts = workbook_drafts(google_sheets_source(&url), &opts)?;
        Ok(drafts
            .into_iter()
            .take(MAX_ITEMS)
            .map(|d| finish(d, &opts, &nav, culture))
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
    super::on_eval_thread(move || {
        let culture = Culture::from_name(opts.culture.as_deref().unwrap_or("en-US"));
        let drafts = folder_drafts(source, name, &opts, &nav)?;
        Ok(drafts
            .into_iter()
            .take(MAX_ITEMS)
            .map(|d| finish(d, &opts, &nav, culture))
            .collect())
    })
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
