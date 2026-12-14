//! `file.redact` / `bicraft-cli redact` (ROADMAP M11.37): a copy of a PBIX, PBIT or PBIP with its
//! connection strings, credentials, server and database names, file paths and URLs (and, with
//! `data`, the stored text values) replaced by stable placeholders, so a file can be shared in a
//! bug report. The idea comes from DashCraft's `redact.rs`; this is our own code.
//!
//! 1. **Collect.** The model's M (partitions and shared expressions) is scanned token by token
//!    (`bicraft_data::m::scan`): the text arguments of data source functions (any call outside
//!    the standard library's namespaces, `Sql.Database("srv", "db")`), the values of credential
//!    record fields (`[Password = "…"]`), the parameters passed to a source function, the names
//!    an item access navigates to (`Source{[Name = "db"]}`, `{[Schema = "dbo", Item = "T"]}`),
//!    and any literal that reads as a URL, an absolute path or a connection string; the queries
//!    of a `DataMashup` part (an older model's Power Query document) are scanned the same way,
//!    member by member. The model's
//!    `connectionString`, `server`, `database`, `url`, `path`, `account` and credential
//!    properties (legacy data sources), and strings of the model, the report and the package's
//!    other text parts that read as a URL or an absolute path or hold one in a sentence, are
//!    collected too.
//! 2. **Replace.** Every string of the model, the report and the other text parts has each
//!    collected value replaced by its placeholder (`server_1`, `database_1`, `path_1.csv`,
//!    `https://redacted.invalid/url_1`, `connection_1`, `credential_1`): the same value always
//!    gets the same placeholder, so the queries keep their shape. Values of fewer than 4
//!    characters are replaced only where they are the whole string. A navigated database name
//!    is collected like a source's database argument; a navigated schema or item becomes
//!    `schema_N` / `item_N` in the queries only, since it is often also the name of a model
//!    table, which is kept. With `data`, every stored text value of the import and calculated
//!    tables becomes `value_N`, and so do the texts of the queries' literal data (Enter data's
//!    compressed rows, `#table` rows), the text literals inside braces of calculated tables'
//!    DAX (`DATATABLE` rows, `{…}` tables), the text literals of measures and calculated
//!    columns (but `FORMAT`'s format) and the report's literals of those values. Numbers,
//!    dates and logicals are kept, stored or written as text: a typed column must still read
//!    them. The `SecurityBindings` part (stored credentials) is left out. A `DataMashup` part
//!    has its M documents redacted as the model's queries are (the same placeholders), and
//!    its permissions, metadata XML and other text parts as text parts; its permission
//!    bindings are kept as they are.
//! 3. **Write and check.** The copy is written by `file.save_as` in a private session (PBIX:
//!    the tables keep their stored data, read back instead of running their redacted queries;
//!    PBIP: a new project whose `.pbi` folder holds only `cache.abf`, rebuilt the same way from
//!    the source's), opened again, and every byte of it (the decompressed `DataModel`,
//!    `cache.abf` and `DataMashup` parts too, in UTF-8 and UTF-16LE) is searched for the
//!    collected values, and its
//!    queries for the navigated names: if one survives, the copy is deleted and the command
//!    fails.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bicraft_data::m::scan::TextLiteral;
use bicraft_model::SemanticModel;
use bicraft_pbix::structural::{DataModelEditor, StructuralData};
use bicraft_vertipaq::CellValue;
use serde_json::{Map, Value, json};

use crate::params::{allow, opt_bool, str_param};
use crate::{Session, Source};

/// Shorter values are replaced only where they are a whole string, and not searched for in the
/// written bytes (they would match by chance).
const MIN_SUBSTRING: usize = 4;
/// Most distinct values collected (secrets) or data values replaced.
const MAX_VALUES: usize = 5_000_000;
/// Most files of a written project checked.
const MAX_PROJECT_FILES: usize = 100_000;

/// Namespaces of the M standard library: their functions read no data source.
const STD_NAMESPACES: &[&str] = &[
    "Table",
    "List",
    "Text",
    "Number",
    "Date",
    "DateTime",
    "DateTimeZone",
    "Time",
    "Duration",
    "Record",
    "Value",
    "Splitter",
    "Combiner",
    "Comparer",
    "Replacer",
    "Binary",
    "BinaryFormat",
    "Json",
    "Csv",
    "Lines",
    "Character",
    "Byte",
    "Int8",
    "Int16",
    "Int32",
    "Int64",
    "Single",
    "Double",
    "Decimal",
    "Currency",
    "Percentage",
    "Logical",
    "Expression",
    "Function",
    "Type",
    "Uri",
    "Xml",
    "Excel",
    "Parquet",
    "Pdf",
    "Cube",
    "Error",
    "Diagnostics",
    "Guid",
    "Variable",
    "Precision",
    "Order",
    "JoinKind",
    "JoinAlgorithm",
    "MissingField",
    "QuoteStyle",
    "Occurrence",
    "RoundingMode",
    "ExtraValues",
    "GroupKind",
    "Compression",
    "BinaryEncoding",
    "TextEncoding",
    "Culture",
    "Embedded",
    "Html",
];

/// Record fields whose text is a credential.
const CREDENTIAL_FIELDS: &[&str] = &[
    "password",
    "pwd",
    "secret",
    "clientsecret",
    "token",
    "accesstoken",
    "apikey",
    "key",
    "authorization",
    "username",
    "user",
    "uid",
    "userid",
    "accountkey",
    "sharedaccesssignature",
    "sas",
];

/// Fields of an item access's record that name what is navigated to.
const NAV_FIELDS: &[&str] = &["name", "schema", "item", "database", "catalog"];

/// Model properties whose strings are redacted, with the kind of their values.
const PROPERTY_KINDS: &[(&str, &str)] = &[
    ("connectionstring", "connection"),
    ("server", "server"),
    ("database", "database"),
    ("url", ""),
    ("path", ""),
    ("account", "server"),
    ("domain", "server"),
    ("username", "credential"),
    ("password", "credential"),
    ("credential", "credential"),
    ("credentials", "credential"),
];

/// The collected values and their placeholders.
#[derive(Default)]
struct Redactor {
    /// value → placeholder.
    map: HashMap<String, String>,
    /// values by length, longest first (rebuilt before replacing).
    ordered: Vec<String>,
    counters: HashMap<&'static str, usize>,
    by_kind: Vec<(&'static str, String)>,
    /// data values (whole strings only).
    data: HashMap<String, String>,
    /// navigated schema and item names → placeholder (replaced in the queries only).
    nav: HashMap<String, String>,
}

fn is_url(s: &str) -> bool {
    let l = s.trim().to_ascii_lowercase();
    [
        "http://", "https://", "ftp://", "sftp://", "abfss://", "wasbs://", "adl://", "jdbc:", "file://",
    ]
    .iter()
    .any(|p| l.starts_with(p))
        && !l.starts_with("https://developer.microsoft.com/json-schemas/")
        && !l.starts_with("http://www.w3.org/")
        && !l.starts_with("http://schemas.")
}

/// The URLs written inside a longer text (a text box's sentence, a tooltip): from a scheme to
/// the next space, quote or bracket.
fn embedded_urls(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for scheme in ["http://", "https://", "ftp://", "sftp://", "file://"] {
        let mut from = 0;
        while let Some(at) = s.get(from..).and_then(|rest| rest.find(scheme)) {
            let start = from + at;
            let tail = s.get(start..).unwrap_or_default();
            let end = tail
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']' | '}' | ',')
                })
                .unwrap_or(tail.len());
            let url = tail
                .get(..end)
                .unwrap_or_default()
                .trim_end_matches(['.', ';', ':']);
            if url.len() > scheme.len() && is_url(url) && out.len() < 64 {
                out.push(url);
            }
            from = start + scheme.len();
        }
    }
    out
}

/// The absolute paths written inside a longer text (`Exported from C:\Data\Q3 sales.xlsx
/// daily`): from a drive (`C:\`), a UNC (`\\server`) or a `/a/b` start to the next space; a
/// Windows path goes on over a space while the next word holds a `\` or `/`.
fn embedded_paths(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() && out.len() < 64 {
        let before = i.checked_sub(1).and_then(|j| b.get(j)).copied();
        let boundary =
            before.is_none_or(|c| !c.is_ascii_alphanumeric() && c != b'\\' && c != b'/' && c != b':');
        let at = |k: usize| b.get(i + k).copied();
        let drive = at(0).is_some_and(|c| c.is_ascii_alphabetic())
            && at(1) == Some(b':')
            && matches!(at(2), Some(b'\\' | b'/'));
        let unc =
            at(0) == Some(b'\\') && at(1) == Some(b'\\') && at(2).is_some_and(|c| c.is_ascii_alphanumeric());
        let unix = at(0) == Some(b'/')
            && at(1).is_some_and(|c| c.is_ascii_alphanumeric())
            && before.is_none_or(|c| c.is_ascii_whitespace() || matches!(c, b'(' | b'"' | b'\''));
        if !(boundary && (drive || unc || unix)) {
            i += 1;
            continue;
        }
        let rest = s.get(i..).unwrap_or_default();
        let word_end = |t: &str| {
            t.find(|c: char| c.is_whitespace() || matches!(c, '"' | '<' | '>' | '|' | '*' | '?'))
                .unwrap_or(t.len())
        };
        let mut end = word_end(rest);
        if !unix {
            // a Windows path goes on over spaces while the next word continues it
            loop {
                let tail = rest.get(end..).unwrap_or_default();
                let spaces = tail.len() - tail.trim_start_matches(' ').len();
                let next = tail.get(spaces..).unwrap_or_default();
                let w = word_end(next);
                let word = next.get(..w).unwrap_or_default();
                if spaces == 0
                    || w == 0
                    || !(word.contains('\\') || word.contains('/'))
                    || word.contains("://")
                {
                    break;
                }
                end += spaces + w;
            }
        }
        let path = rest
            .get(..end)
            .unwrap_or_default()
            .trim_end_matches(['.', ',', ';', ':', ')', '\'']);
        if path.len() > 3 && is_path(path) {
            out.push(path);
        }
        i += end.max(1);
    }
    out
}

fn is_path(s: &str) -> bool {
    let b = s.as_bytes();
    let drive = matches!(b, [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic());
    let unix = s
        .strip_prefix('/')
        .is_some_and(|rest| rest.contains('/') && !s.contains(' ') && !s.contains("//"));
    drive || s.starts_with("\\\\") || unix
}

fn is_connection_string(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    s.contains('=')
        && s.contains(';')
        && [
            "server=",
            "data source=",
            "database=",
            "initial catalog=",
            "uid=",
            "user id=",
            "pwd=",
            "password=",
            "dsn=",
            "provider=",
            "host=",
        ]
        .iter()
        .any(|k| l.contains(k))
}

impl Redactor {
    fn add(&mut self, value: &str, kind: &'static str) {
        let v = value.trim();
        if v.len() < 2 || self.map.contains_key(v) || self.map.len() >= MAX_VALUES || self.is_placeholder(v) {
            return;
        }
        let kind = if kind.is_empty() { classify(v, None) } else { kind };
        let n = self.counters.entry(kind).or_insert(0);
        *n += 1;
        let ph = match kind {
            "server" => format!("server_{n}.redacted.invalid"),
            "database" => format!("database_{n}"),
            "url" => format!("https://redacted.invalid/url_{n}"),
            "path" => {
                let ext = v
                    .rsplit_once('.')
                    .map(|(_, e)| e)
                    .filter(|e| (1..=5).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()));
                match ext {
                    Some(e) => format!("C:\\redacted\\path_{n}.{e}"),
                    None => format!("C:\\redacted\\path_{n}"),
                }
            }
            "connection" => format!("connection_{n}"),
            "credential" => format!("credential_{n}"),
            _ => format!("text_{n}"),
        };
        self.by_kind.push((kind, ph.clone()));
        self.map.insert(v.to_string(), ph);
    }

    /// A navigated schema or item name, replaced in the queries only.
    fn add_nav(&mut self, value: &str, kind: &'static str) {
        if value.is_empty()
            || self.map.contains_key(value.trim())
            || self.nav.contains_key(value)
            || self.nav.len() >= MAX_VALUES
            || self.is_placeholder(value)
        {
            return;
        }
        let n = self.counters.entry(kind).or_insert(0);
        *n += 1;
        let ph = format!("{kind}_{n}");
        self.by_kind.push((kind, ph.clone()));
        self.nav.insert(value.to_string(), ph);
    }

    /// `expr` with its navigated names replaced; `None` when none is.
    fn nav_rewrite(&self, expr: &str) -> Option<String> {
        let (lits, _) = bicraft_data::m::scan::text_literals(expr, &bicraft_data::Limits::default()).ok()?;
        let edits: Vec<((usize, usize), String)> = nav_literals(&lits)
            .into_iter()
            .filter_map(|(l, _)| {
                let ph = self.nav.get(&l.value).or_else(|| self.map.get(l.value.trim()))?;
                Some((l.span, m_text(ph)))
            })
            .collect();
        splice(expr, edits)
    }

    fn is_placeholder(&self, v: &str) -> bool {
        v.contains("redacted.invalid") || v.starts_with("C:\\redacted\\")
    }

    fn data_value(&mut self, v: &str) -> String {
        if v.is_empty() {
            return String::new();
        }
        if let Some(p) = self.data.get(v) {
            return p.clone();
        }
        let p = format!("value_{}", self.data.len() + 1);
        if self.data.len() < MAX_VALUES {
            self.data.insert(v.to_string(), p.clone());
        }
        p
    }

    fn freeze(&mut self) {
        let mut v: Vec<String> = self.map.keys().cloned().collect();
        v.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        self.ordered = v;
    }

    /// `s` with every collected value replaced.
    fn text(&self, s: &str) -> String {
        if let Some(p) = self.map.get(s.trim()).filter(|_| s.trim().len() == s.len()) {
            return p.clone();
        }
        if let Some(p) = self.data.get(s) {
            return p.clone();
        }
        // a DAX/report literal of a data value: 'value'
        if let Some(inner) = s.strip_prefix('\'').and_then(|x| x.strip_suffix('\''))
            && let Some(p) = self.data.get(&inner.replace("''", "'"))
        {
            return format!("'{p}'");
        }
        let mut out = s.to_string();
        for k in &self.ordered {
            if k.len() < MIN_SUBSTRING || !out.contains(k.as_str()) {
                continue;
            }
            if let Some(p) = self.map.get(k) {
                out = out.replace(k.as_str(), p);
                // the M spelling of a value holding quotes
                if k.contains('"') {
                    out = out.replace(&k.replace('"', "\"\""), &p.replace('"', "\"\""));
                }
            }
        }
        out
    }

    fn value(&self, v: &mut Value) {
        match v {
            Value::String(s) => *s = self.text(s),
            Value::Array(a) => a.iter_mut().for_each(|x| self.value(x)),
            Value::Object(o) => {
                for (k, x) in o.iter_mut() {
                    if k == "$schema" {
                        continue;
                    }
                    self.value(x);
                }
            }
            _ => {}
        }
    }

    /// Collects the URLs and absolute paths among the strings of `v`.
    fn collect_strings(&mut self, v: &Value, depth: usize) {
        if depth > 200 {
            return;
        }
        match v {
            Value::String(s) if is_url(s) || is_path(s) => self.add(s, ""),
            Value::String(s) => {
                for u in embedded_urls(s) {
                    self.add(u, "url");
                }
                for p in embedded_paths(s) {
                    self.add(p, "path");
                }
            }
            Value::Array(a) => a.iter().for_each(|x| self.collect_strings(x, depth + 1)),
            Value::Object(o) => {
                for (k, x) in o {
                    if k != "$schema" {
                        self.collect_strings(x, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }

    /// Collects the strings under the model's connection and credential properties.
    fn collect_properties(&mut self, v: &Value, depth: usize) {
        if depth > 200 {
            return;
        }
        match v {
            Value::Array(a) => a.iter().for_each(|x| self.collect_properties(x, depth + 1)),
            Value::Object(o) => {
                for (k, x) in o {
                    let lk = k.to_ascii_lowercase();
                    match PROPERTY_KINDS.iter().find(|(p, _)| *p == lk) {
                        Some((_, kind)) => self.collect_all(x, kind, depth + 1),
                        None => self.collect_properties(x, depth + 1),
                    }
                }
            }
            _ => {}
        }
    }

    fn collect_all(&mut self, v: &Value, kind: &'static str, depth: usize) {
        if depth > 200 {
            return;
        }
        match v {
            Value::String(s) => {
                let k = if kind.is_empty() || is_connection_string(s) {
                    classify(s, None)
                } else {
                    kind
                };
                self.add(s, k);
            }
            Value::Array(a) => a.iter().for_each(|x| self.collect_all(x, kind, depth + 1)),
            Value::Object(o) => o.values().for_each(|x| self.collect_all(x, kind, depth + 1)),
            _ => {}
        }
    }

    /// Collects the values of one M expression; `params`: the model's shared expressions by
    /// lower-case name.
    fn collect_m(&mut self, expr: &str, params: &HashMap<String, String>) {
        let limits = bicraft_data::Limits::default();
        let Ok((lits, idents)) = bicraft_data::m::scan::text_literals(expr, &limits) else {
            // not M we can scan: the content heuristics only
            return;
        };
        for l in &lits {
            if let Some(f) = &l.field
                && CREDENTIAL_FIELDS.contains(&f.to_ascii_lowercase().as_str())
            {
                self.add(&l.value, "credential");
            } else if let Some((call, pos)) = l.call.as_ref().filter(|(c, _)| is_source(c)) {
                self.add(&l.value, classify(&l.value, Some((call, *pos))));
            } else if is_url(&l.value) || is_path(&l.value) || is_connection_string(&l.value) {
                self.add(&l.value, "");
            }
        }
        for (l, kind) in nav_literals(&lits) {
            if kind == "database" {
                self.add(&l.value, "database");
            } else {
                self.add_nav(&l.value, kind);
            }
        }
        for i in idents.iter().filter(|i| is_source(&i.call)) {
            let Some(p) = params.get(&i.name.to_lowercase()) else {
                continue;
            };
            // the parameter's value: its first text literal
            if let Ok((plits, _)) = bicraft_data::m::scan::text_literals(p, &limits)
                && let Some(first) = plits.first()
            {
                self.add(&first.value, classify(&first.value, Some((&i.call, i.position))));
            }
        }
    }

    fn collect_model(&mut self, m: &SemanticModel) {
        let params = model_params(m);
        for e in &m.expressions {
            self.collect_m(&e.expression, &params);
        }
        for t in &m.tables {
            for p in &t.partitions {
                if let Some(e) = &p.expression
                    && crate::mquery::is_m(&p.source_type)
                {
                    self.collect_m(e, &params);
                }
            }
        }
        if let Ok(v) = serde_json::to_value(m) {
            self.collect_properties(&v, 0);
            self.collect_strings(&v, 0);
        }
    }
}

/// The model's shared expressions by lower-case name.
fn model_params(m: &SemanticModel) -> HashMap<String, String> {
    m.expressions
        .iter()
        .map(|e| (e.name.to_lowercase(), e.expression.clone()))
        .collect()
}

/// A function outside the standard library (a data source).
fn is_source(call: &str) -> bool {
    match call.split_once('.') {
        Some((ns, _)) => !STD_NAMESPACES.iter().any(|s| s.eq_ignore_ascii_case(ns)),
        None => false,
    }
}

/// The literals naming what an item access navigates to, with their kind (`database`,
/// `schema` or `item`): by the record's `Kind` field, else by the field (`Schema`, `Item`,
/// `Database`; a `Name` alone in its record, as after `Sql.Databases`, names a database).
fn nav_literals(lits: &[TextLiteral]) -> Vec<(&TextLiteral, &'static str)> {
    let mut records: HashMap<usize, (usize, Option<&str>)> = HashMap::new();
    for l in lits {
        if let (Some(sel), Some(f)) = (l.selector, l.field.as_deref()) {
            let e = records.entry(sel).or_insert((0, None));
            e.0 += 1;
            if f.eq_ignore_ascii_case("kind") {
                e.1 = Some(l.value.as_str());
            }
        }
    }
    let mut out = Vec::new();
    for l in lits {
        let (Some(sel), Some(f)) = (l.selector, l.field.as_deref()) else {
            continue;
        };
        let f = f.to_ascii_lowercase();
        if !NAV_FIELDS.contains(&f.as_str()) {
            continue;
        }
        let (fields, kind) = records.get(&sel).copied().unwrap_or((1, None));
        let kind = match kind.map(str::to_ascii_lowercase).as_deref() {
            Some("database" | "catalog") => "database",
            Some("schema") => "schema",
            Some(_) => "item",
            None => match f.as_str() {
                "schema" => "schema",
                "database" | "catalog" => "database",
                "name" if fields == 1 => "database",
                _ => "item",
            },
        };
        out.push((l, kind));
    }
    out
}

/// An M (or DAX) text literal.
fn m_text(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// `src` with each byte range replaced; `None` without edits. The ranges are in order and do
/// not overlap (tokens of one scan).
fn splice(src: &str, edits: Vec<((usize, usize), String)>) -> Option<String> {
    if edits.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(src.len());
    let mut at = 0usize;
    for ((start, end), new) in edits {
        out.push_str(src.get(at..start)?);
        out.push_str(&new);
        at = end;
    }
    out.push_str(src.get(at..)?);
    Some(out)
}

/// A text that reads as a number, a date, a time or a logical: kept under `data`, since a typed
/// column reads it from the text.
fn keeps_type(s: &str) -> bool {
    let t = s.trim();
    t.is_empty()
        || matches!(t.to_ascii_lowercase().as_str(), "true" | "false" | "null")
        || (t.bytes().any(|c| c.is_ascii_digit())
            && t.bytes().all(|c| c.is_ascii_digit() || b"+-.,:/ TZ".contains(&c)))
}

/// The text literals inside braces of a DAX expression (`DATATABLE` rows, `{…}` tables) passed
/// to `f`; `None` when none changes.
fn dax_literal_rows(expr: &str, f: &mut dyn FnMut(&str) -> Option<String>) -> Option<String> {
    use bicraft_dax::TokenKind as K;
    let mut depth = 0usize;
    let mut edits = Vec::new();
    for t in bicraft_dax::tokenize(expr) {
        match &t.kind {
            K::LBrace => depth += 1,
            K::RBrace => depth = depth.saturating_sub(1),
            K::Str(v) if depth > 0 => {
                if let Some(new) = f(v).filter(|n| n != v) {
                    edits.push(((t.span.start, t.span.end), m_text(&new)));
                }
            }
            _ => {}
        }
    }
    splice(expr, edits)
}

/// Every text literal of a DAX expression (a measure, a calculated column) passed to `f`,
/// except the format argument of `FORMAT`, which shapes the result rather than holds data;
/// `None` when none changes.
fn dax_text_literals(expr: &str, f: &mut dyn FnMut(&str) -> Option<String>) -> Option<String> {
    use bicraft_dax::TokenKind as K;
    // per open parenthesis: whether it is `FORMAT(`'s, and the argument reached
    let mut parens: Vec<(bool, usize)> = Vec::new();
    let mut after_format = false;
    let mut edits = Vec::new();
    for t in bicraft_dax::tokenize(expr) {
        match &t.kind {
            K::LParen => parens.push((after_format, 0)),
            K::RParen => {
                parens.pop();
            }
            K::Comma => {
                if let Some((_, arg)) = parens.last_mut() {
                    *arg += 1;
                }
            }
            K::Str(v) => {
                let format_arg = matches!(parens.last(), Some((true, 1)));
                if !format_arg && let Some(new) = f(v).filter(|n| n != v) {
                    edits.push(((t.span.start, t.span.end), m_text(&new)));
                }
            }
            _ => {}
        }
        after_format = matches!(&t.kind, K::Ident(name) if name.eq_ignore_ascii_case("FORMAT"));
    }
    splice(expr, edits)
}

/// Every M text of the model (shared expressions, M partitions) through `f`.
fn rewrite_m(
    m: &mut SemanticModel,
    f: &mut dyn FnMut(&str) -> Result<Option<String>, String>,
) -> Result<(), String> {
    for e in &mut m.expressions {
        if let Some(new) = f(&e.expression)? {
            e.expression = new;
        }
    }
    for t in &mut m.tables {
        for p in &mut t.partitions {
            if !crate::mquery::is_m(&p.source_type) {
                continue;
            }
            if let Some(e) = &mut p.expression
                && let Some(new) = f(e)?
            {
                *e = new;
            }
        }
    }
    Ok(())
}

fn is_calculated(source_type: &str) -> bool {
    source_type.eq_ignore_ascii_case("calculated")
}

/// With `data`: the queries' literal data and calculated tables' DAX literal rows get the data
/// placeholders (before the stored values, so the same text gets the same one).
fn redact_literal_data(r: &mut Redactor, m: &mut SemanticModel) -> Result<(), String> {
    let limits = bicraft_data::Limits::default();
    rewrite_m(m, &mut |e| {
        match bicraft_data::m::scan::map_literal_data(e, &limits, &mut |v| {
            (!keeps_type(v)).then(|| r.data_value(v))
        }) {
            Ok(new) => Ok(new),
            Err(bicraft_data::Error::InvalidTable(why)) => Err(format!(
                "with data, a query's literal data cannot be replaced ({why})"
            )),
            // M the scanner cannot read holds no literal data it could replace
            Err(_) => Ok(None),
        }
    })?;
    for t in &mut m.tables {
        for p in &mut t.partitions {
            if !is_calculated(&p.source_type) {
                continue;
            }
            if let Some(e) = &mut p.expression
                && let Some(new) = dax_literal_rows(e, &mut |v| (!keeps_type(v)).then(|| r.data_value(v)))
            {
                *e = new;
            }
        }
        // measures' and calculated columns' text literals: the same text, the same placeholder
        // as in the stored data, so a filter on a value still finds its rows
        for ms in &mut t.measures {
            if let Some(new) =
                dax_text_literals(&ms.expression, &mut |v| (!keeps_type(v)).then(|| r.data_value(v)))
            {
                ms.expression = new;
            }
        }
        for c in &mut t.columns {
            if let Some(e) = &mut c.expression
                && let Some(new) = dax_text_literals(e, &mut |v| (!keeps_type(v)).then(|| r.data_value(v)))
            {
                *e = new;
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The DataMashup part
// ---------------------------------------------------------------------------------------------

/// Decompression caps of the ZIPs inside a `DataMashup`.
const MASHUP_LIMITS: bicraft_opc::ReadLimits = bicraft_opc::ReadLimits {
    max_part_bytes: 512 * 1024 * 1024,
    max_total_bytes: 1024 * 1024 * 1024,
};
/// How deep ZIPs nested in a `DataMashup`'s package (its `Content/` parts) are opened.
const MASHUP_ZIP_DEPTH: usize = 3;

/// Called with each part's name and bytes: its new bytes, `None` to keep it, or an error.
type PartVisitor<'a> = dyn FnMut(&str, &[u8]) -> Result<Option<Vec<u8>>, String> + 'a;

fn is_mashup(name: &str) -> bool {
    name.eq_ignore_ascii_case("DataMashup")
}

fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

fn is_m_part(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".m")
}

/// Each part of a ZIP inside a `DataMashup` (and of ZIPs nested in it) through `f`, with its
/// name; the ZIP written again when `f` changed a part, else `None`.
fn walk_zip(bytes: &[u8], depth: usize, f: &mut PartVisitor<'_>) -> Result<Option<Vec<u8>>, String> {
    let mut pkg = bicraft_opc::Package::read_bytes_with(bytes, &MASHUP_LIMITS)
        .map_err(|e| format!("a ZIP inside the DataMashup part does not read: {e}"))?;
    let mut changed = false;
    for part in &mut pkg.parts {
        let new = if is_zip(&part.data) && depth < MASHUP_ZIP_DEPTH {
            walk_zip(&part.data, depth + 1, f)?
        } else {
            f(&part.name, &part.data)?
        };
        if let Some(new) = new {
            part.data = new;
            changed = true;
        }
    }
    if !changed {
        return Ok(None);
    }
    pkg.to_bytes()
        .map(Some)
        .map_err(|e| format!("a ZIP inside the DataMashup part cannot be written: {e}"))
}

/// Each part of a `DataMashup` (the package's and the metadata content's parts, the
/// permissions and the metadata XML) through `f`; the part written again when one changed. A
/// metadata block that does not read as one is kept as is (the check scans its bytes).
fn walk_mashup(bytes: &[u8], f: &mut PartVisitor<'_>) -> Result<Option<Vec<u8>>, String> {
    use bicraft_pbix::mashup::{DataMashup, MashupMetadata};
    let mut dm = DataMashup::read(bytes).map_err(|e| e.to_string())?;
    let mut changed = false;
    if let Some(new) = walk_zip(&dm.package, 0, f)? {
        dm.package = new;
        changed = true;
    }
    if let Some(new) = f("Permissions.xml", &dm.permissions)? {
        dm.permissions = new;
        changed = true;
    }
    if let Ok(mut meta) = MashupMetadata::read(&dm.metadata) {
        let mut meta_changed = false;
        if let Some(new) = f("Metadata.xml", &meta.xml)? {
            meta.xml = new;
            meta_changed = true;
        }
        if is_zip(&meta.content)
            && let Some(new) = walk_zip(&meta.content, 0, f)?
        {
            meta.content = new;
            meta_changed = true;
        }
        if meta_changed {
            dm.metadata = meta.to_bytes().map_err(|e| e.to_string())?;
            changed = true;
        }
    }
    if !changed {
        return Ok(None);
    }
    dm.to_bytes().map(Some).map_err(|e| e.to_string())
}

/// The M documents of a `DataMashup` (its `.m` parts), as text.
fn mashup_m_documents(bytes: &[u8]) -> Result<Vec<String>, String> {
    let mut docs = Vec::new();
    walk_mashup(bytes, &mut |name, data| {
        if is_m_part(name) {
            let (text, _) = bicraft_opc::decode_text(name, data).map_err(|e| format!("{name}: {e}"))?;
            docs.push(text);
        }
        Ok(None)
    })?;
    Ok(docs)
}

/// Collects the values of a `DataMashup`'s queries: each member of its section documents, with
/// the model's parameters and the document's own members as parameters.
fn collect_mashup(
    r: &mut Redactor,
    bytes: &[u8],
    model_params: &HashMap<String, String>,
) -> Result<(), String> {
    let limits = bicraft_data::Limits::default();
    for doc in mashup_m_documents(bytes)? {
        let body = doc.trim_start_matches('\u{feff}');
        match bicraft_data::m::scan::section_members(body, &limits) {
            Ok((_, members)) => {
                let mut params = model_params.clone();
                for m in &members {
                    params
                        .entry(m.name.to_lowercase())
                        .or_insert_with(|| m.expression.clone());
                }
                for m in &members {
                    r.collect_m(&m.expression, &params);
                }
            }
            Err(_) => r.collect_m(body, model_params),
        }
    }
    Ok(())
}

/// An M document of a `DataMashup` redacted as the model's queries are: the navigated names,
/// with `data` the literal data, then every collected value.
fn redact_m_document(r: &mut Redactor, text: &str, data: bool) -> Result<String, String> {
    let mut text = r.nav_rewrite(text).unwrap_or_else(|| text.to_string());
    if data {
        let limits = bicraft_data::Limits::default();
        match bicraft_data::m::scan::map_literal_data(&text, &limits, &mut |v| {
            (!keeps_type(v)).then(|| r.data_value(v))
        }) {
            Ok(Some(new)) => text = new,
            Err(bicraft_data::Error::InvalidTable(why)) => {
                return Err(format!(
                    "with data, the DataMashup part's literal data cannot be replaced ({why})"
                ));
            }
            // M the scanner cannot read holds no literal data it could replace
            Ok(None) | Err(_) => {}
        }
    }
    Ok(r.text(&text))
}

/// The `DataMashup` part with its queries, settings and metadata redacted.
fn redact_mashup(r: &mut Redactor, bytes: &[u8], data: bool) -> Result<Vec<u8>, String> {
    let new = walk_mashup(bytes, &mut |name, part| {
        if is_m_part(name) {
            let (text, enc) = bicraft_opc::decode_text(name, part).map_err(|e| format!("{name}: {e}"))?;
            let new = redact_m_document(r, &text, data)?;
            return Ok((new != text).then(|| bicraft_opc::encode_text(&new, enc)));
        }
        Ok(redact_text_part(r, name, part))
    })
    .map_err(|e| {
        format!("the DataMashup part cannot be redacted ({e}), so its queries would keep their values")
    })?;
    Ok(new.unwrap_or_else(|| bytes.to_vec()))
}

/// The kind of a value, by its content, else by its place among the source function's
/// arguments (the first: a server, a URL or a path; the second: a database).
fn classify(v: &str, call: Option<(&str, usize)>) -> &'static str {
    if is_connection_string(v) {
        "connection"
    } else if is_url(v) {
        "url"
    } else if is_path(v) {
        "path"
    } else {
        match call {
            Some((c, _))
                if c.to_ascii_lowercase().starts_with("odbc.")
                    || c.to_ascii_lowercase().starts_with("oledb.") =>
            {
                "connection"
            }
            Some((_, 0)) => "server",
            Some((_, 1)) => "database",
            _ => "text",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The command
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Package,
    Project,
}

fn ext(p: &Path) -> Option<String> {
    p.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
}

/// The model with its connection strings, credentials, server and database names, paths, URLs
/// and navigated names replaced as steps 1 and 2 replace them (the model only, stored data
/// untouched): what `model.document {m_source: "redact"}` documents.
pub(crate) fn redact_model(model: &SemanticModel) -> Result<SemanticModel, String> {
    let mut r = Redactor::default();
    r.collect_model(model);
    r.freeze();
    let mut m = model.clone();
    rewrite_m(&mut m, &mut |e| Ok(r.nav_rewrite(e)))?;
    redacted(&r, &m)
}

fn redacted<T: serde::Serialize + serde::de::DeserializeOwned>(r: &Redactor, x: &T) -> Result<T, String> {
    let mut v = serde_json::to_value(x).map_err(|e| e.to_string())?;
    r.value(&mut v);
    serde_json::from_value(v).map_err(|e| format!("internal: the redacted copy does not read back: {e}"))
}

pub(crate) fn file_redact(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["path", "out", "data", "overwrite"])?;
    let path = str_param(p, "path")?.to_string();
    let out = str_param(p, "out")?.to_string();
    let data = opt_bool(p, "data")?.unwrap_or(false);
    let overwrite = opt_bool(p, "overwrite")?.unwrap_or(false);
    if path.trim().is_empty() || out.trim().is_empty() {
        return Err("`path` and `out` must not be empty".into());
    }
    let (pin, pout) = (PathBuf::from(&path), PathBuf::from(&out));
    let kind = match ext(&pin).as_deref() {
        Some(e @ ("pbix" | "pbit")) => {
            if ext(&pout).as_deref() != Some(e) {
                return Err(format!("`out` must be a .{e} file, as `path`"));
            }
            Kind::Package
        }
        Some("pbip") => Kind::Project,
        _ if pin.is_dir() => Kind::Project,
        _ => return Err("`path` must be a .pbix, .pbit or .pbip (or a PBIP project folder)".into()),
    };
    if kind == Kind::Project && ext(&pout).as_deref() != Some("pbip") {
        return Err("`out` must be a .pbip path (the new project's name and folder)".into());
    }
    if pin == pout {
        return Err("`out` must differ from `path`".into());
    }

    let mut private = s.private();
    private.execute("file.open", &json!({"path": path}))?;
    let model = private.model.clone().ok_or_else(|| {
        private
            .model_error
            .clone()
            .unwrap_or_else(|| "the file has no model".into())
    })?;
    let report = private.report.clone();

    // 1. collect
    let mut r = Redactor::default();
    r.collect_model(&model);
    if let Some(rep) = &report
        && let Ok(v) = serde_json::to_value(rep)
    {
        r.collect_strings(&v, 0);
    }
    let mut removed = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    if let Some(Source::Package { package, .. }) = private.source.as_ref() {
        for part in &package.parts {
            if is_data_model(&part.name) || part.is_deferred() {
                continue;
            }
            if is_mashup(&part.name) {
                collect_mashup(&mut r, &part.data, &model_params(&model)).map_err(|e| {
                    format!("the DataMashup part cannot be read ({e}), so its queries cannot be redacted")
                })?;
                continue;
            }
            if let Some(v) = json_part(&part.name, &part.data) {
                r.collect_properties(&v, 0);
                r.collect_strings(&v, 0);
            }
        }
    }
    r.freeze();

    // 2. replace
    let mut model1 = model.clone();
    rewrite_m(&mut model1, &mut |e| Ok(r.nav_rewrite(e)))?;
    if data {
        redact_literal_data(&mut r, &mut model1)?;
    }
    let model2 = redacted(&r, &model1)?;
    let report2 = match &report {
        Some(rep) => Some(redacted(&r, rep)?),
        None => None,
    };
    let mut data_values = 0usize;
    let mut cache_bytes: Option<Vec<u8>> = None;
    match kind {
        Kind::Package => {
            let Some(Source::Package { package, .. }) = private.source.as_mut() else {
                return Err("internal: the package went away".into());
            };
            // the other parts first (the report parts are written again below)
            let mut parts = Vec::new();
            for part in std::mem::take(&mut package.parts) {
                if part.name.eq_ignore_ascii_case(bicraft_pbix::SECURITY_BINDINGS) {
                    removed.push(part.name.clone());
                    continue;
                }
                if part.is_deferred() && is_mashup(&part.name) {
                    return Err(
                        "the DataMashup part is too large to be read, so its queries cannot be redacted"
                            .into(),
                    );
                }
                if is_data_model(&part.name) || part.is_deferred() {
                    parts.push(part);
                    continue;
                }
                let mut part = part;
                if is_mashup(&part.name) {
                    part.data = redact_mashup(&mut r, &part.data, data)?;
                    parts.push(part);
                    continue;
                }
                if let Some(bytes) = redact_text_part(&r, &part.name, &part.data) {
                    part.data = bytes;
                }
                parts.push(part);
            }
            package.parts = parts;
            // the model
            let is_pbix = package.get(bicraft_pbix::DATA_MODEL).is_some()
                && package.get(bicraft_pbix::DATA_MODEL_SCHEMA).is_none();
            if is_pbix {
                let part = package
                    .get(bicraft_pbix::DATA_MODEL)
                    .ok_or("internal: no DataModel part")?;
                let name = part.name.clone();
                let bytes = part.bytes().map_err(|e| e.to_string())?.into_owned();
                let (bytes, n) = write_data_model(&bytes, &model2, data, &mut r)?;
                data_values = n;
                package.put(&name, bytes, true);
            } else {
                *package = bicraft_pbix::write_model(package, &model2).map_err(|e| e.to_string())?;
                if data {
                    notes.push(
                        "a PBIT holds no stored data: `data` replaced its queries' literal data only".into(),
                    );
                }
            }
            private.model = Some(model2);
            private.dirty = false;
        }
        Kind::Project => {
            let cache = match private.source.as_ref() {
                Some(Source::Project { project, .. }) => {
                    bicraft_pbip::read_cache_abf(project).map_err(|e| e.to_string())
                }
                _ => Ok(None),
            };
            match cache.and_then(|c| c.map(|c| project_cache(&c, &model2, data, &mut r)).transpose()) {
                Ok(Some((bytes, n))) => {
                    data_values = n;
                    cache_bytes = Some(bytes);
                    notes.push(
                        "the copy's .pbi folder holds only cache.abf, rebuilt from the redacted model: local \
                         settings and editor state are not copied"
                            .into(),
                    );
                }
                Ok(None) => {
                    notes.push("the source has no .pbi/cache.abf: the copy holds no data".into());
                    if data {
                        notes.push("`data` replaced the queries' literal data only".into());
                    }
                }
                Err(e) => notes.push(format!(
                    "no .pbi/cache.abf was written ({e}): the copy holds no data until it is refreshed"
                )),
            }
            private.source = None;
            private.cache_abf = None;
            private.model = Some(model2);
            private.dirty = true;
            private.diagram_layout = private.diagram_layout.as_deref().map(|d| r.text(d));
        }
    }
    // the report's data literals once the data values are known
    let report2 = match (report2, data) {
        (Some(rep), true) => Some(redacted(&r, &rep)?),
        (rep, _) => rep,
    };
    let has_report = report2.is_some();
    private.report = report2;
    private.report_dirty = has_report;

    // 3. write, reopen, check
    let saved = private.execute("file.save_as", &json!({"path": out, "overwrite": overwrite}))?;
    let saved_path = saved
        .get("saved")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .or_else(|| {
            private
                .source
                .as_ref()
                .map(|s| crate::commands::source_path(s).to_path_buf())
        })
        .ok_or("internal: the copy's path is unknown")?;
    let written = written_files(kind, &saved_path, &model_name_of(&saved_path));
    let check = (|| -> Result<u64, String> {
        if let Some(bytes) = &cache_bytes {
            let project = bicraft_pbip::locate(&saved_path).map_err(|e| e.to_string())?;
            bicraft_pbip::write_cache_abf(&project, bytes)
                .map_err(|e| format!("the copy's .pbi/cache.abf cannot be written: {e}"))?;
        }
        let mut again = s.private();
        again
            .execute("file.open", &json!({"path": out}))
            .map_err(|e| format!("the redacted copy does not open again: {e}"))?;
        if let Some(m) = again.model.as_ref() {
            verify_nav(&r, m)?;
        }
        verify(&r, &written)
    })();
    let scanned = match check {
        Ok(n) => n,
        Err(e) => {
            for f in &written {
                let _ = if f.is_dir() {
                    std::fs::remove_dir_all(f)
                } else {
                    std::fs::remove_file(f)
                };
            }
            return Err(format!("{e}; the copy was deleted"));
        }
    };
    let mut kinds: Map<String, Value> = Map::new();
    for (k, _) in &r.by_kind {
        let n = kinds.get(*k).and_then(Value::as_u64).unwrap_or(0);
        kinds.insert((*k).to_string(), json!(n + 1));
    }
    Ok(json!({
        "from": path,
        "out": saved_path.display().to_string(),
        "redacted": r.by_kind.len(),
        "kinds": kinds,
        "placeholders": r.by_kind.iter().map(|(k, p)| json!({"kind": k, "placeholder": p})).collect::<Vec<_>>(),
        "data": data,
        "data_values": data_values,
        "removed_parts": removed,
        "verified": {"bytes_scanned": scanned, "survivors": 0},
        "notes": notes,
    }))
}

/// A viewer's Redact a copy (`{action: "redact", data?}`, [`crate::Session::export_view`]): the
/// saved file of `s` redacted by [`file_redact`] in a session of its own that writes under the
/// temporary folder; the copy is read back (a project as a ZIP of its folder) and the folder
/// removed, so nothing is written in the workspace. The answer is `file.redact`'s without `from`
/// and `out`: what was replaced and the check of the written bytes, never a path or an original
/// value.
pub(crate) fn redact_on(s: &Session, p: &Value) -> Result<crate::export_data::ViewExport, String> {
    allow(p, &["data"])?;
    let data = opt_bool(p, "data")?.unwrap_or(false);
    let from = match &s.source {
        Some(Source::Package { path, .. } | Source::Project { path, .. }) => path.clone(),
        Some(Source::Bim { .. }) => {
            return Err("a redacted copy is made of a .pbix, .pbit or .pbip file, not a .bim".into());
        }
        None => return Err("the file is not saved yet: save it, then redact a copy".into()),
    };
    let ext = match ext(&from).as_deref() {
        Some(e @ ("pbix" | "pbit")) => e.to_string(),
        _ => "pbip".to_string(),
    };
    let stem = from
        .file_stem()
        .and_then(|x| x.to_str())
        .map(|n| format!("{n}-redacted"))
        .filter(|n| bicraft_pbip::validate_project_name(n).is_ok())
        .unwrap_or_else(|| "report-redacted".into());
    let dir = crate::convert::scratch_dir()?;
    let shown = dir.display().to_string();
    let source = from.display().to_string();
    let hide = |e: &str| {
        e.replace(&shown, "(a temporary folder)")
            .replace(&source, "(the saved file)")
    };
    let run = || -> Result<crate::export_data::ViewExport, String> {
        let to = dir.join(format!("{stem}.{ext}"));
        let mut private = Session::default();
        let done = private.execute(
            "file.redact",
            &json!({"path": source, "out": to.display().to_string(), "data": data}),
        )?;
        let (name, bytes) = if ext == "pbip" {
            (format!("{stem}.zip"), crate::convert::zip_folder(&dir)?)
        } else {
            (
                format!("{stem}.{ext}"),
                crate::convert::read_capped(&to, "redacted")?,
            )
        };
        let mut result = Map::new();
        for k in [
            "redacted",
            "kinds",
            "placeholders",
            "data",
            "data_values",
            "removed_parts",
            "verified",
        ] {
            if let Some(v) = done.get(k) {
                result.insert(k.into(), v.clone());
            }
        }
        let notes: Vec<Value> = done
            .get("notes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|n| json!(hide(n)))
            .collect();
        result.insert("notes".into(), json!(notes));
        result.insert("bytes".into(), json!(bytes.len()));
        Ok(crate::export_data::ViewExport {
            result: Value::Object(result),
            name,
            bytes,
        })
    };
    let r = run().map_err(|e| hide(&e));
    let _ = std::fs::remove_dir_all(&dir);
    r
}

fn is_data_model(name: &str) -> bool {
    name.eq_ignore_ascii_case(bicraft_pbix::DATA_MODEL)
}

fn model_name_of(p: &Path) -> String {
    p.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
}

/// The files and folders the save wrote: the package, or the project's `.pbip` and its two
/// folders.
fn written_files(kind: Kind, saved: &Path, name: &str) -> Vec<PathBuf> {
    match kind {
        Kind::Package => vec![saved.to_path_buf()],
        Kind::Project => {
            let dir = saved.parent().unwrap_or(Path::new("."));
            vec![
                saved.to_path_buf(),
                dir.join(format!("{name}.SemanticModel")),
                dir.join(format!("{name}.Report")),
            ]
        }
    }
}

/// A text part read as JSON (UTF-8 or UTF-16), when it is JSON.
fn json_part(name: &str, bytes: &[u8]) -> Option<Value> {
    let (text, _) = bicraft_opc::decode_text(name, bytes).ok()?;
    let t = text.trim_start_matches('\u{feff}').trim_start();
    if !(t.starts_with('{') || t.starts_with('[')) {
        return None;
    }
    serde_json::from_str(t).ok()
}

/// A text part with the values replaced (JSON through its strings, other text as is); `None`
/// for a binary part or one that does not change.
fn redact_text_part(r: &Redactor, name: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let lname = name.to_ascii_lowercase();
    let texty = [".json", ".xml", ".txt", ".m", ".tmdl", ".bim", ".pq"]
        .iter()
        .any(|e| lname.ends_with(e))
        || !lname.contains('.')
        || lname.ends_with("layout");
    if !texty {
        return None;
    }
    let (text, enc) = bicraft_opc::decode_text(name, bytes).ok()?;
    if text.chars().any(|c| c == '\0') {
        return None;
    }
    let new = match json_part(name, bytes) {
        Some(mut v) => {
            r.value(&mut v);
            let new = serde_json::to_string(&v).ok()?;
            if new == serde_json::to_string(&json_part(name, bytes)?).ok()? {
                return None;
            }
            new
        }
        None => {
            let new = r.text(&text);
            if new == text {
                return None;
            }
            new
        }
    };
    Some(bicraft_opc::encode_text(&new, enc))
}

/// A project's `.pbi/cache.abf` rebuilt for the redacted model (aligned with the cache's own
/// model first, as a conversion does), and the number of data values replaced.
fn project_cache(
    cache: &[u8],
    model: &SemanticModel,
    data: bool,
    r: &mut Redactor,
) -> Result<(Vec<u8>, usize), String> {
    let cached = bicraft_pbix::read_data_model(cache).map_err(|e| format!("it cannot be read: {e}"))?;
    let aligned = crate::convert::align_with_cache(model, &cached);
    write_data_model(cache, &aligned, data, r)
}

/// A `DataModel` (a PBIX part or a project's `cache.abf`) with the redacted model: each table
/// whose (redacted) query changed keeps its stored rows; with `data`, every import and
/// calculated table's stored text values are replaced. Returns its bytes and the number of
/// distinct data values replaced.
fn write_data_model(
    bytes: &[u8],
    model: &SemanticModel,
    data: bool,
    r: &mut Redactor,
) -> Result<(Vec<u8>, usize), String> {
    let editor =
        DataModelEditor::open(bytes, &bicraft_pbix::DataModelLimits::default()).map_err(|e| e.to_string())?;
    let import: Vec<String> = model
        .tables
        .iter()
        .filter(|t| {
            !t.partitions.is_empty()
                && t.partitions
                    .iter()
                    .all(|p| crate::mquery::is_m(&p.source_type) || is_calculated(&p.source_type))
                && editor.row_count(&t.name).ok().flatten().is_some()
        })
        .map(|t| t.name.clone())
        .collect();
    let refresh: Vec<String> = if data { import.clone() } else { Vec::new() };
    let changes = editor.changes_refreshing(model, &refresh);
    if changes.is_empty() {
        let out = editor
            .write(model, &StructuralData::default())
            .map_err(|e| e.to_string())?;
        return Ok((out, r.data.len()));
    }
    let stored: Vec<String> = changes
        .replaced_tables
        .iter()
        .filter(|t| import.iter().any(|i| i.eq_ignore_ascii_case(t)))
        .cloned()
        .collect();
    let ld = crate::pbix_struct::Load {
        stored,
        ..crate::pbix_struct::Load::files(None)
    };
    let mut g = crate::pbix_struct::gather(&changes, model, &editor, bytes, &ld)
        .map_err(|e| format!("the redacted model cannot be written into this PBIX: {e}"))?;
    if data {
        // Each distinct text in first-occurrence order: the same values as row by row.
        let mut redact = |values: &bicraft_vertipaq::CodedColumn| {
            values
                .map_distinct(|d| {
                    d.iter()
                        .map(|v| match v {
                            CellValue::Text(s) => CellValue::Text(r.data_value(s)),
                            v => v.clone(),
                        })
                        .collect()
                })
                .map_err(|e| e.to_string())
        };
        for t in &mut g.data.tables {
            for c in &mut t.columns {
                c.values = redact(&c.values)?;
            }
        }
        for c in &mut g.data.columns {
            c.values = redact(&c.values)?;
        }
    }
    let out = editor
        .write_refreshed(&g.model, &g.data, &g.partitions, &refresh, None)
        .map_err(|e| e.to_string())?;
    Ok((out, r.data.len()))
}

// ---------------------------------------------------------------------------------------------
// The check of the written copy
// ---------------------------------------------------------------------------------------------

/// Searches every written byte for the collected values; returns the bytes scanned.
fn verify(r: &Redactor, written: &[PathBuf]) -> Result<u64, String> {
    let needles: Vec<(&str, Vec<u8>, Vec<u8>)> = r
        .map
        .keys()
        .filter(|k| k.len() >= MIN_SUBSTRING)
        .map(|k| {
            let utf16: Vec<u8> = k.encode_utf16().flat_map(u16::to_le_bytes).collect();
            (k.as_str(), k.as_bytes().to_vec(), utf16)
        })
        .collect();
    let finders: Vec<(&str, memchr::memmem::Finder<'_>, memchr::memmem::Finder<'_>)> = needles
        .iter()
        .map(|(k, a, b)| (*k, memchr::memmem::Finder::new(a), memchr::memmem::Finder::new(b)))
        .collect();
    let mut scanned = 0u64;
    let mut scan = |what: &str, bytes: &[u8]| -> Result<(), String> {
        scanned = scanned.saturating_add(bytes.len() as u64);
        for (k, a, b) in &finders {
            if a.find(bytes).is_some() || b.find(bytes).is_some() {
                let kind = r
                    .map
                    .get(*k)
                    .and_then(|p| r.by_kind.iter().find(|(_, x)| x == p))
                    .map_or("value", |(k, _)| *k);
                let hint = if what.contains("DataModel") || what.contains("cache.abf") {
                    " (it is in the stored data: run with data: true)"
                } else {
                    ""
                };
                return Err(format!("a redacted {kind} survives in {what}{hint}"));
            }
        }
        Ok(())
    };
    let mut files = Vec::new();
    for w in written {
        collect_files(w, &mut files);
    }
    if files.len() > MAX_PROJECT_FILES {
        return Err(format!("more than {MAX_PROJECT_FILES} files written"));
    }
    for f in &files {
        let bytes = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
        let label = f
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("a file")
            .to_string();
        scan(&label, &bytes)?;
        if label == "cache.abf"
            && let Ok((_, Some(abf))) =
                bicraft_pbix::read_data_model_keeping(&bytes, &bicraft_pbix::DataModelLimits::default())
        {
            scan("the decompressed .pbi/cache.abf", &abf)?;
        }
        let is_pkg = matches!(ext(f).as_deref(), Some("pbix" | "pbit"));
        if is_pkg {
            let pkg = bicraft_opc::Package::read_bytes(&bytes).map_err(|e| e.to_string())?;
            for part in &pkg.parts {
                scan(&format!("part {}", part.name), &part.data)?;
                if is_data_model(&part.name)
                    && let Ok((_, Some(abf))) = bicraft_pbix::read_data_model_keeping(
                        &part.data,
                        &bicraft_pbix::DataModelLimits::default(),
                    )
                {
                    scan("the decompressed DataModel", &abf)?;
                }
                if is_mashup(&part.name) {
                    walk_mashup(&part.data, &mut |name, data| {
                        scan(&format!("the DataMashup part's {name}"), data)?;
                        if is_m_part(name)
                            && let Ok((text, _)) = bicraft_opc::decode_text(name, data)
                            && let Some(kind) = nav_survivor(r, &text)
                        {
                            return Err(format!(
                                "a redacted {kind} name survives in the DataMashup part's queries"
                            ));
                        }
                        Ok(None)
                    })
                    .map_err(|e| format!("the copy's DataMashup part does not read back: {e}"))?;
                }
            }
        }
    }
    Ok(scanned)
}

/// Fails when a query of the reopened copy still navigates to a redacted schema or item name.
fn verify_nav(r: &Redactor, m: &SemanticModel) -> Result<(), String> {
    if r.nav.is_empty() {
        return Ok(());
    }
    let texts = m.expressions.iter().map(|e| e.expression.as_str()).chain(
        m.tables
            .iter()
            .flat_map(|t| &t.partitions)
            .filter(|p| crate::mquery::is_m(&p.source_type))
            .filter_map(|p| p.expression.as_deref()),
    );
    for e in texts {
        if let Some(kind) = nav_survivor(r, e) {
            return Err(format!("a redacted {kind} name survives in a query"));
        }
    }
    Ok(())
}

/// The kind of a redacted schema or item name an M text still navigates to.
fn nav_survivor(r: &Redactor, m: &str) -> Option<&'static str> {
    if r.nav.is_empty() {
        return None;
    }
    let (lits, _) = bicraft_data::m::scan::text_literals(m, &bicraft_data::Limits::default()).ok()?;
    nav_literals(&lits)
        .into_iter()
        .find(|(l, _)| r.nav.contains_key(&l.value))
        .map(|(_, kind)| kind)
}

fn collect_files(p: &Path, out: &mut Vec<PathBuf>) {
    if out.len() > MAX_PROJECT_FILES {
        return;
    }
    if p.is_dir() {
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                collect_files(&e.path(), out);
            }
        }
    } else if p.is_file() {
        out.push(p.to_path_buf());
    }
}
