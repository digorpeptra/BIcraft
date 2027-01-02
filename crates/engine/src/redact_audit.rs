//! What the finished copy of `file.redact` still says that is not known to be harmless, each with its place.
//! It reads the written file alone: what the redaction meant to do does not count.
//!
//! Role: validate text (vocabulary)

use std::collections::BTreeSet;

use bicraft_daxlang::Class;
use bicraft_model::{SemanticModel, Table};
use serde_json::Value;

use crate::redact::{
    is_font, is_model_text, is_packaging, is_picture, is_visual_code, keeps_type, literal, nested_json,
    text_part,
};
use crate::redact_known::{Known, is_culture, is_format, is_guid};
use crate::redact_plain;
use crate::redact_strip::{empty, formula_text, is_description, is_formula, is_no_query};

/// Deepest object read.
const MAX_DEPTH: usize = 200;

/// Longest name of the storage compared with those of the model.
const MAX_STORED_NAME: usize = 2_000;

/// Properties of a model that hold the name of an object, or of a folder shown to a reader.
const NAMES: &[&str] = &[
    "name",
    "table",
    "column",
    "measure",
    "hierarchy",
    "relationship",
    "display_folder",
    "displayFolder",
    "source_column",
    "sourceColumn",
    "sort_by_column",
    "sortByColumn",
    "from_table",
    "from_column",
    "to_table",
    "to_column",
    "folder",
    "queryGroup",
    "baseColumn",
    "baseTable",
    "defaultColumn",
    "defaultHierarchy",
    "entityName",
    "schemaName",
    "expressionSource",
    "dataSource",
    "translatedCaption",
    "translatedDisplayFolder",
    "parameterValuesColumn",
    "displayName",
    "nativeQueryRef",
    "queryRef",
    "NativeReferenceName",
    "Entity",
    "Property",
    "Hierarchy",
    "Level",
    "Name",
    "groupName",
    "parentGroupName",
];
/// The properties the engine writes in its own spelling.
const TYPED: &[&str] = &[
    "compatibility_level",
    "database_extra",
    "extra",
    "lineage_tag",
    "is_hidden",
    "data_type",
    "source_column",
    "format_string",
    "display_folder",
    "summarize_by",
    "sort_by_column",
    "data_category",
    "from_table",
    "from_column",
    "to_table",
    "to_column",
    "is_active",
    "cross_filtering_behavior",
    "from_cardinality",
    "to_cardinality",
    "source_type",
    "source_extra",
    "model_permission",
    "table_permissions",
    "filter_expression",
    "memberName",
    "memberId",
    "memberType",
    "identityProvider",
    "members",
    "modifiedTime",
    "refreshedTime",
    "structureModifiedTime",
    "createdTimestamp",
    "lastUpdate",
    "lastSchemaUpdate",
    "lastProcessed",
    "id",
    "Version",
    "annotations",
    "server",
    "database",
    "protocol",
    "address",
    "credential",
    "Username",
    "Password",
    "EncryptConnection",
    "AuthenticationKind",
    "PrivacySetting",
    "account",
    "password",
    "timeout",
    "options",
    "url",
    "path",
    "schema",
    "object",
    "isolation",
    "contextExpression",
];

/// Bare words that a function takes as an argument.
const DAX_WORDS: &str = "\
    STRING INTEGER DOUBLE CURRENCY BOOLEAN DATETIME VARIANT DAY WEEK MONTH QUARTER YEAR HOUR MINUTE SECOND ASC DESC BLANKS \
    DEFAULT FIRST LAST KEEP ROWS COLUMNS SKIP DENSE BOTH NONE ONEWAY ONEWAY_LEFTFILTERSRIGHT ONEWAY_RIGHTFILTERSLEFT ABS REL \
    TEXT ALPHABETICAL TRUE FALSE HIGHESTPARENT LOWESTPARENT AXIS COLLAPSE EXPAND NORMALIZE WEIGHTED EXACT INFINITY";
/// The names of the properties of a stored database.
const DATABASE_WORDS: &str = "\
    SCHEMAVERSION RESTOREABFSOURCE MAXID LASTSCHEMAVERSION LASTPBIPUBLICXMLACOMMITTEDTIME \
    LASTMETADATACHANGEFORSYNCCOMMITTED LASTCUBESCHEMACHANGE LASTCUBEDATACHANGE LASTCOMMITTED DATASOURCEVERSION \
    DATABASEBLOCKINGSTATE PARENT_POS MULTI_LEVEL_ID FIRST_CHILD_POS CHILD_COUNT POS_TO_ID ID_TO_POS INDEX RowNumber PartitionStorage tbl prt idf idfmeta dictionary hidx hash \
    db cub det dim xml sum MIN MAX Model \
    ReadWrite TabularMetadata ddl500_500 bin CryptKey metadata sqlitedb";

/// The extensions a package gives a type to, whether or not it has such a part.
const KNOWN_EXTENSIONS: &[&str] = &[
    "json", "xml", "rels", "png", "jpg", "jpeg", "gif", "svg", "bmp", "js", "css", "txt", "m", "pbiviz",
    "tmdl", "abf",
];

/// What the reading found.
pub(crate) struct Audit<'a> {
    known: &'a Known,
    /// The text values of the stored rows were replaced.
    data: bool,
    /// The names of the copy's parts in small letters, from each folder on.
    parts: std::collections::HashSet<String>,
    /// Kept because it is known to be harmless, or has to be there: a code and a place.
    pub kept: BTreeSet<(&'static str, String)>,
    /// Kept, and read by nobody.
    pub doubts: BTreeSet<(&'static str, String)>,
}

impl<'a> Audit<'a> {
    pub(crate) fn new(known: &'a Known, data: bool) -> Self {
        let mut kept = BTreeSet::new();
        kept.insert(("words", "every part".to_string()));
        Audit {
            known,
            data,
            parts: Default::default(),
            kept,
            doubts: BTreeSet::new(),
        }
    }

    fn doubt(&mut self, code: &'static str, place: &str) {
        self.doubts.insert((code, place.to_string()));
    }

    fn names(&mut self, place: &str) {
        // (a column's are its table's)
        let place = place.split_once('[').map_or(place, |(t, _)| t);
        if !self.kept.contains(&("names", place.to_string())) {
            self.kept.insert(("names", place.to_string()));
        }
    }

    /// The rows a table of the copy has.
    pub(crate) fn rows(&mut self, t: &Table) {
        self.doubt(if self.data { "numbers" } else { "rows" }, &t.name);
    }

    // -----------------------------------------------------------------------------------------
    // The model
    // -----------------------------------------------------------------------------------------

    pub(crate) fn model(&mut self, m: &SemanticModel) {
        self.names("tables");
        for t in &m.tables {
            let empty = empty(t);
            for p in t
                .partitions
                .iter()
                .filter(|p| crate::mquery::is_m(&p.source_type))
            {
                match p.expression.as_deref() {
                    Some(e) if e != empty && e.starts_with("let\n    Source = #table(") => self.rows(t),
                    Some(e) if e != empty => self.doubt("query_kept", &t.name),
                    _ => {}
                }
            }
        }
        if !m.expressions.is_empty() {
            self.names("queries and parameters");
        }
        for e in &m.expressions {
            if !is_no_query(&e.expression) {
                self.doubt("query_kept", &e.name);
            }
        }
        let Ok(Value::Object(root)) = serde_json::to_value(m) else {
            self.doubt("part_unread", "model");
            return;
        };
        for (k, v) in &root {
            match k.as_str() {
                "tables" => self.each(v, "", &mut |a, x, name| a.table(x, name)),
                "expressions" | "roles" => {
                    if k == "roles" && v.as_array().is_some_and(|a| !a.is_empty()) {
                        self.names("roles");
                    }
                    self.each(v, "", &mut |a, x, name| a.tree(x, "", name, 0));
                }
                "relationships" => self.tree(v, k, "relationships", 0),
                "extra" => {
                    for (k, v) in v.as_object().into_iter().flatten() {
                        let place = match k.as_str() {
                            "queryGroups" => "query groups",
                            "cultures" | "dataSources" | "perspectives" | "functions" => k,
                            _ => "model",
                        };
                        self.word(k, "model");
                        if matches!(k.as_str(), "cultures" | "dataSources" | "functions") {
                            self.each(v, &format!("{place} "), &mut |a, x, name| a.tree(x, "", name, 0));
                        } else {
                            self.tree(v, k, place, 0);
                        }
                    }
                }
                _ => self.tree(v, k, "model", 0),
            }
        }
    }

    /// Each object of a list through `f`, with the place its name gives.
    fn each(&mut self, v: &Value, before: &str, f: &mut dyn FnMut(&mut Self, &Value, &str)) {
        for x in v.as_array().into_iter().flatten() {
            let name = x.get("name").and_then(Value::as_str).unwrap_or_default();
            f(self, x, &format!("{before}{name}"));
        }
    }

    fn table(&mut self, v: &Value, name: &str) {
        self.names(name);
        for (k, x) in v.as_object().into_iter().flatten() {
            if matches!(k.as_str(), "columns" | "measures") {
                self.each(x, "", &mut |a, x, own| {
                    a.tree(x, "", &format!("{name}[{own}]"), 0);
                });
            } else {
                self.word(k, name);
                self.tree(x, k, name, 0);
            }
        }
    }

    /// The name of a property that is no word of the format is its author's.
    fn word(&mut self, k: &str, place: &str) {
        if !(self.known.is_word(k) || TYPED.contains(&k) || self.known.harmless(k)) {
            self.doubt("property", place);
        }
    }

    fn tree(&mut self, v: &Value, key: &str, place: &str, depth: usize) {
        if depth > MAX_DEPTH {
            self.doubt("too_deep", place);
            return;
        }
        match v {
            Value::String(s) => self.string(s, key, place),
            // (its annotations are Power BI's: the others are out)
            Value::Array(all) if matches!(key, "annotations" | "extendedProperties") => {
                for a in all {
                    let name = a.get("name").and_then(Value::as_str).unwrap_or_default();
                    if !self
                        .known
                        .annotation(name, a.get("value").unwrap_or(&Value::Null))
                    {
                        self.doubt("property", place);
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| self.tree(x, key, place, depth + 1)),
            Value::Object(o) => {
                let is_m = ["kind", "source_type", "type"]
                    .iter()
                    .any(|k| o.get(*k).and_then(Value::as_str).is_some_and(crate::mquery::is_m));
                for (k, x) in o {
                    self.word(k, place);
                    if (is_formula(k) || k == "sourceExpression")
                        && let Some(text) = formula_text(x)
                    {
                        let policy = matches!(k.as_str(), "sourceExpression" | "pollingExpression");
                        // (a query was looked at by itself)
                        if !(is_m || policy) {
                            self.formula(&text, place);
                        } else if k == "pollingExpression" && !is_no_query(&text) {
                            self.doubt("query_kept", place);
                        }
                        continue;
                    }
                    self.tree(x, k, place, depth + 1);
                }
            }
            _ => {}
        }
    }

    fn string(&mut self, s: &str, key: &str, place: &str) {
        if s.is_empty() || self.known.harmless(s) {
            return;
        }
        if NAMES.contains(&key) {
            self.names(place);
        } else if key == "format_string" || key == "targetFormatString" || key == "formatString" {
            if !is_format(s) {
                self.doubt("format_text", place);
            }
        } else if is_guid(s) && !matches!(key, "value" | "Value")
            || is_culture(s) && key.to_ascii_lowercase().contains("culture")
        {
            // (an identifier under a name that says so)
        } else if key.ends_with("Time") && s.bytes().all(|b| b.is_ascii_digit() || b"-:.TZ+".contains(&b)) {
            // when it was changed
        } else {
            self.doubt(
                if is_description(key) {
                    "report_text"
                } else {
                    "property"
                },
                place,
            );
        }
    }

    /// The texts, the numbers and the words of a formula.
    fn formula(&mut self, dax: &str, place: &str) {
        if self.formula_says(dax) {
            self.doubt("formula_text", place);
        }
    }

    /// Whether a formula holds a text, a long number, a comment or a word that is no name of its own.
    fn formula_says(&self, dax: &str) -> bool {
        let toks = bicraft_daxlang::lex(dax);
        let text = |i: usize| {
            toks.get(i)
                .and_then(|t| dax.get(t.range.clone()))
                .unwrap_or_default()
        };
        // (the parameters of a function and the variables are names; names are said to be kept)
        let function = dax.contains("=>");
        let variables: std::collections::HashSet<&str> = (0..toks.len())
            .filter(|i| text(*i).eq_ignore_ascii_case("VAR"))
            .map(|i| text(i.saturating_add(1)))
            .collect();
        toks.iter().enumerate().any(|(i, t)| {
            let own = text(i);
            match t.class {
                Class::Comment => true,
                Class::String => {
                    let inner = own.strip_prefix('"').and_then(|x| x.strip_suffix('"'));
                    !inner.is_some_and(|x| self.known.harmless(&x.replace("\"\"", "\"")))
                }
                // (`1000000` is a scale)
                Class::Number => {
                    let digits = own.trim_start_matches('0').trim_end_matches('0');
                    digits.bytes().filter(u8::is_ascii_digit).count() > 4
                }
                Class::Plain => {
                    !function
                        && !variables.contains(own)
                        && !self.known.harmless(own)
                        && !DAX_WORDS.split_whitespace().any(|w| w.eq_ignore_ascii_case(own))
                }
                _ => false,
            }
        })
    }

    // -----------------------------------------------------------------------------------------
    // The other parts
    // -----------------------------------------------------------------------------------------

    /// Notes the parts and files of the copy, whose names are kept.
    pub(crate) fn files(&mut self, names: impl Iterator<Item = String>) {
        for name in names {
            let name = name.to_ascii_lowercase();
            // (a folder within a folder is a level: there are few)
            let folders = name.match_indices('/').take(MAX_DEPTH);
            let tails = folders.filter_map(|(at, _)| name.get(at.saturating_add(1)..));
            self.parts.extend(tails.map(str::to_string));
            self.parts.insert(name);
        }
        self.names("files");
    }

    /// A part of a package or a file of a project.
    pub(crate) fn part(&mut self, name: &str, bytes: &[u8]) {
        let lower = name.replace('\\', "/").to_ascii_lowercase();
        if is_visual_code(name) {
            let folder = name.replace('\\', "/");
            let mut parts = folder
                .split('/')
                .skip_while(|p| !p.eq_ignore_ascii_case("CustomVisuals"));
            let (_, own) = (parts.next(), parts.next().unwrap_or_default());
            self.doubt("visual_code", &format!("CustomVisuals/{own}"));
            return;
        }
        if is_model_text(name) || lower.ends_with(".abf") {
            return;
        }
        if is_picture(name) || lower.ends_with(".svg") {
            if is_font(name) {
                self.doubt("font", name);
            } else if !redact_plain::is_plain_picture(name, bytes) {
                self.doubt("picture", name);
            }
            return;
        }
        let Some((text, _)) = text_part(name, bytes) else {
            if !redact_plain::is_plain_picture(name, bytes) {
                self.doubt("part_unknown", name);
            }
            return;
        };
        // the images of one's own a theme holds (`crate::patterns`)
        if text.contains("data:image/") && !self.plain_pictures(&text) {
            self.doubt("picture", name);
        }
        if is_packaging(name) {
            self.packaging(name, &text);
            return;
        }
        if let Some(v) = nested_json(&text) {
            self.document(&v, "", name, name, 0);
            return;
        }
        if lower.ends_with(".dax") {
            self.names(name);
            self.formula(text.trim_start_matches('\u{feff}'), name);
            return;
        }
        if !self.known.harmless(text.trim_start_matches('\u{feff}')) {
            self.doubt("file_text", name);
        }
    }

    /// Whether the pictures a text holds are all plain ones (`crate::redact_plain`).
    fn plain_pictures(&self, text: &str) -> bool {
        match nested_json(text) {
            Some(old) => {
                let mut new = old.clone();
                redact_plain::pictures(&mut new, &mut Default::default(), 0);
                new == old
            }
            None => redact_plain::only_plain_urls(text),
        }
    }

    /// The types and the links of a package: the names of its parts and published addresses.
    fn packaging(&mut self, name: &str, text: &str) {
        let parts = &self.parts;
        let of_a_part = |v: &str| {
            let v = v.trim_start_matches("../").to_ascii_lowercase();
            KNOWN_EXTENSIONS.contains(&v.as_str()) || parts.contains(&v)
        };
        let known = |v: &str| {
            let v = v.trim_start_matches('/');
            v.starts_with("http://schemas.openxmlformats.org/") && !v.contains(['?', '#', '@', ' '])
                || v.starts_with("http://schemas.microsoft.com/") && !v.contains(['?', '#', '@', ' '])
                || ["application/", "text/", "image/", "font/"]
                    .iter()
                    .any(|p| v.starts_with(p))
                    && v.len() < 100
                || ["1.0", "utf-8", "UTF-8", "Internal"].contains(&v)
                || v.starts_with('R') && v.len() <= 20 && v.bytes().all(|b| b.is_ascii_alphanumeric())
                || v.starts_with("rId") && v.len() <= 8
                || self.known.harmless(v)
                || of_a_part(v)
        };
        let odd = text.contains("<!--") || text.split('"').skip(1).step_by(2).any(|v| !known(v));
        // (what stands between the marks)
        let outside = text.split('<').skip(1).any(|p| {
            p.split_once('>')
                .is_some_and(|(_, after)| after.chars().any(|c| !c.is_whitespace()))
        });
        if odd || outside {
            self.doubt("file_text", name);
        }
    }

    /// Where the names of a part's objects are said to be.
    fn names_of(&mut self, part: &str) {
        let l = part.to_ascii_lowercase();
        let place = if l.contains("/bookmarks/") {
            "bookmarks"
        } else if l.ends_with("visual.json") || l.ends_with("mobile.json") {
            "visuals"
        } else if l.ends_with("page.json") || l.ends_with("pages.json") {
            "pages"
        } else if l == "report/layout" {
            "pages, visuals and bookmarks"
        } else {
            part
        };
        self.names(place);
    }

    /// The names a document gives to its objects, for the references of the others.
    pub(crate) fn names_in(v: &Value, out: &mut Vec<String>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        match v {
            Value::String(s) => {
                if let Some(v) = nested_json(s) {
                    Self::names_in(&v, out, depth + 1);
                }
            }
            Value::Array(a) => a.iter().for_each(|x| Self::names_in(x, out, depth + 1)),
            Value::Object(o) => {
                for (k, x) in o {
                    match x {
                        _ if k == "annotations" => {}
                        Value::String(s) if matches!(k.as_str(), "name" | "displayName") => {
                            out.push(s.clone())
                        }
                        x => Self::names_in(x, out, depth + 1),
                    }
                }
            }
            _ => {}
        }
    }

    fn document(&mut self, v: &Value, key: &str, part: &str, place: &str, depth: usize) {
        if depth > MAX_DEPTH {
            self.doubt("too_deep", place);
            return;
        }
        match v {
            Value::String(s) => {
                let text = literal(s);
                let inner = text.as_deref().unwrap_or(s);
                if let Some(v) = nested_json(inner) {
                    self.document(&v, key, part, place, depth + 1);
                } else if matches!(key, "name" | "displayName")
                    || NAMES.contains(&key) && !self.known.harmless(inner)
                {
                    self.names_of(part);
                } else if !self.known.harmless(inner)
                    && !(is_guid(inner) && (key.ends_with("Id") || key == "id" || key.ends_with("Tag")))
                    && !(is_culture(inner) && key.to_ascii_lowercase().contains("culture"))
                {
                    self.doubt("report_text", place);
                }
            }
            Value::Array(a) => a
                .iter()
                .for_each(|x| self.document(x, key, part, place, depth + 1)),
            Value::Object(o) => {
                // (the older form: a page is a part of one file)
                let page = o
                    .get("displayName")
                    .and_then(Value::as_str)
                    .filter(|_| key == "sections");
                let own = page.map(|p| format!("{part}: page {p}"));
                let place = own.as_deref().unwrap_or(place);
                for (k, x) in o {
                    if !(self.known.is_word(k) || self.known.harmless(k)) {
                        self.doubt("report_text", place);
                    }
                    match (k.as_str(), x) {
                        ("annotations", Value::Array(all)) => {
                            let odd = |a: &Value| {
                                let text = |k| a.get(k).and_then(Value::as_str).unwrap_or_default();
                                let gone = text("name")
                                    .strip_prefix("annotation_")
                                    .is_some_and(|n| n.parse::<u32>().is_ok())
                                    && a.as_object().is_some_and(|o| {
                                        o.iter().all(|(k, v)| k == "name" || v.as_str() == Some(""))
                                    });
                                !gone
                                    && !self
                                        .known
                                        .annotation(text("name"), a.get("value").unwrap_or(&Value::Null))
                            };
                            if all.iter().any(odd) {
                                self.doubt("report_text", place);
                            }
                        }
                        ("expression" | "Expression", Value::String(s)) => self.formula(s, place),
                        _ => self.document(x, k, part, place, depth + 1),
                    }
                }
            }
            _ => {}
        }
    }

    // -----------------------------------------------------------------------------------------
    // The stored data
    // -----------------------------------------------------------------------------------------

    /// The records of a backup that the model does not account for: of its metadata database `db` and of its files, whose bytes
    /// `data` reads.
    pub(crate) fn backup(
        &mut self,
        name: &str,
        (db, files): (&[u8], &[bicraft_abf::FileEntry]),
        data: &dyn Fn(&bicraft_abf::FileEntry) -> Option<Vec<u8>>,
        m: &SemanticModel,
    ) {
        let Ok(all) = crate::redact_rows::metadata_texts(db) else {
            self.doubt("data_unread", name);
            return;
        };
        let mut said = std::collections::HashSet::new();
        if let Ok(v) = serde_json::to_value(m) {
            strings(&v, &mut said, 0);
        }
        self.backup_files(name, files, data, &all);
        for (table, text) in all {
            // (the least and the greatest value of a column: the rows are said to be kept, and the
            // texts that took the place of others are numbered)
            let of_rows = table == "AttributeHierarchyStorage"
                && (!self.data
                    || keeps_type(&text)
                    || text
                        .strip_prefix("value_")
                        .is_some_and(|n| n.parse::<u64>().is_ok()));
            let known = of_rows
                || said.contains(text.trim())
                || self.known.harmless(&text)
                || self.storage(&text)
                || nested_json(&text).is_some_and(|v| self.known.all_harmless(&v, 0));
            if !known {
                self.doubt("metadata_record", &table);
            }
        }
    }

    /// The files of a backup that its database does not list, as those a deleted table leaves, and the texts
    /// of its documents.
    fn backup_files(
        &mut self,
        name: &str,
        files: &[bicraft_abf::FileEntry],
        data: &dyn Fn(&bicraft_abf::FileEntry) -> Option<Vec<u8>>,
        records: &[(String, String)],
    ) {
        use bicraft_abf::FileKind as F;
        let listed: std::collections::HashSet<&str> = records
            .iter()
            .filter_map(|(_, t)| t.rsplit(['\\', '/']).next())
            .collect();
        self.names("stored data");
        for f in files {
            let own = f.name();
            match f.kind {
                F::MetadataSqlite | F::CryptKey => {}
                F::Idf | F::IdfMeta | F::Dictionary | F::HashIndex if listed.contains(own) => {}
                F::Xml | F::Partitions | F::BackupLog | F::AdditionalLog => {
                    let text = data(f).and_then(|b| bicraft_opc::decode_text(own, &b).ok());
                    if !text.is_some_and(|(t, _)| self.xml_known(&t)) {
                        self.doubt("backup_text", &format!("{name}: {}", f.kind));
                    }
                }
                _ => self.doubt("old_files", name),
            }
        }
    }

    /// Whether the values of an XML text are all known.
    fn xml_known(&self, xml: &str) -> bool {
        let moment = |v: &str| v.bytes().all(|b| b.is_ascii_digit() || b"-:.TZ+ ".contains(&b));
        let known = |v: &str| {
            let v = v.trim();
            moment(v)
                || self.known.harmless(v)
                || self.storage(v)
                || self.backup_path(v)
                || ["http://schemas.microsoft.com/", "http://www.w3.org/"]
                    .iter()
                    .any(|p| v.starts_with(p) && !v.contains(['?', '@', ' ']))
        };
        xml.split('<').skip(1).all(|p| {
            let (tag, after) = p.split_once('>').unwrap_or((p, ""));
            // (the name a file has in the backup is a number)
            let number = tag == "StoragePath" && after.bytes().all(|b| b.is_ascii_hexdigit());
            // (the name of the database: names are said to be kept)
            let name = tag == "Name";
            !tag.starts_with("!--")
                && (number || name || known(after))
                && tag.split('"').skip(1).step_by(2).all(known)
        })
    }

    /// The path of a file of the backup, in the folder BIcraft writes or the one that took the place of a
    /// machine's: `…\\<database>.0.db\\Sales (12).tbl\\14.prt\\…`.
    fn backup_path(&self, v: &str) -> bool {
        let rest = v
            .strip_prefix(r"\\?\C:\bicraft\Data")
            .or_else(|| Some(v.strip_prefix(r"C:\redacted\")?.trim_start_matches('x')));
        rest.is_some_and(|r| {
            r.split('\\').all(|p| {
                let (id, end) = p.split_once('.').unwrap_or((p, ""));
                let database = (is_guid(id) || self.known.is_stored_name(id)) && self.storage(end);
                database || self.storage(p)
            })
        })
    }

    /// A name that the storage gives: `0.H$Sales (12)$Town (15).POS_TO_ID.0.idf`, `Sales (12).tbl\\14.prt`,
    /// an identifier, a moment.
    fn storage(&self, s: &str) -> bool {
        if s.len() > MAX_STORED_NAME {
            return false;
        }
        let word = |p: &str| {
            p.len() <= 2
                || p.bytes().all(|b| b.is_ascii_digit())
                || is_guid(p)
                || DATABASE_WORDS.split_whitespace().any(|w| w == p)
        };
        let words = |t: &str| t.split(['.', '\\', '$', '/', ' ', ':', '-', '(', ')']).all(word);
        let row_number = s.strip_prefix("RowNumber-").is_some_and(is_guid);
        if row_number || is_guid(s) || is_culture(s) || words(s) {
            return true;
        }
        // an object's name, then its number in parentheses
        let mut rest = s;
        while let Some((name, number, after)) = numbered(rest) {
            // (`1.H$` before it)
            let mut marks = name.char_indices().filter(|(_, c)| matches!(c, '.' | '$' | '\\'));
            let own = |t: &str| {
                self.known.is_stored_name(t)
                    || t.strip_prefix("RowNumber").is_some_and(|x| {
                        x.bytes()
                            .all(|b| b.is_ascii_hexdigit() || matches!(b, b' ' | b'-'))
                    })
            };
            let found = own(name)
                || marks.any(|(i, c)| {
                    let (head, tail) = (name.get(..i), name.get(i.saturating_add(c.len_utf8())..));
                    head.is_some_and(words) && tail.is_some_and(|t| t.is_empty() || own(t))
                });
            if !found || number.is_empty() {
                return false;
            }
            rest = after;
        }
        words(rest)
    }
}

/// `s` cut at its first ` (123)`: what is before, the number, what is after.
fn numbered(s: &str) -> Option<(&str, &str, &str)> {
    for (at, _) in s.match_indices('(') {
        let rest = s.get(at.saturating_add(1)..)?;
        let end = rest.find(|c: char| !c.is_ascii_digit())?;
        if end > 0 && rest.get(end..)?.starts_with(')') {
            let name = s.get(..at)?;
            return Some((
                name.strip_suffix(' ').unwrap_or(name),
                rest.get(..end)?,
                rest.get(end.saturating_add(1)..)?,
            ));
        }
    }
    None
}

/// Every string of `v`, and its lines joined.
fn strings(v: &Value, out: &mut std::collections::HashSet<String>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    match v {
        Value::String(s) => {
            out.insert(s.trim().to_string());
        }
        Value::Array(a) => {
            if let Some(t) = formula_text(v) {
                out.insert(t.trim().to_string());
            }
            a.iter().for_each(|x| strings(x, out, depth + 1));
        }
        Value::Object(o) => o.values().for_each(|x| strings(x, out, depth + 1)),
        _ => {}
    }
}
