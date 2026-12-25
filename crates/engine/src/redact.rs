//! `file.redact` / `bicraft-cli redact` (ROADMAP M11.37): a copy of a PBIX, PBIT, PBIP or
//! model.bim with its connection strings, credentials, accounts, server and database names, file
//! paths and URLs (and, with `data`, the stored text values) replaced by stable placeholders, so a
//! file can be shared in a bug report. The idea comes from DashCraft's `redact.rs`; this is our own
//! code.
//!
//! 1. **Collect.** A value is a secret by its place or by what it looks like. By place: in the
//!    queries (`redact_m.rs`), the arguments of data source functions, through steps, parameters
//!    and concatenations, credential fields and steps, and the names an item access navigates
//!    to, the queries of a `DataMashup` part included; the model's `connectionString`, `server`,
//!    `password`… properties; any property or annotation named as a credential (`apiKey`,
//!    `accessToken`), in the model, the report, its bookmarks and its custom visuals' settings;
//!    role members. By content (`redact_find.rs`): URLs, absolute paths, connection strings,
//!    e-mail addresses, `password=…` pairs, the shapes of well-known keys, in every string and
//!    in JSON kept inside a string.
//! 2. **Replace.** The same value always gets the same placeholder (`server_1.redacted.invalid`,
//!    `database_1`, `C:\\redacted\\path_1.csv`, `credential_1`), so the queries keep their shape. A
//!    value that is short (under 4 characters), or that the name of a table, column, measure or
//!    query holds too, is replaced at its places only, and so are navigated schemas and items:
//!    the model's names are kept. With `data`, stored text values become `value_N`, with the
//!    literals that repeat them. Files are patched value by value (`redact_patch.rs`): every
//!    other byte stays, and a part or file without a secret is copied as it is. A `DataModel`
//!    that holds one is written again with its rows. `SecurityBindings` is left out.
//! 3. **Write and check.** The copy is opened again: it must hold the redacted model and a report
//!    of the same shape, and every byte of it (the decompressed `DataModel`, `cache.abf` and
//!    `DataMashup` too, UTF-8 and UTF-16LE) is searched for the replaced values. A survivor
//!    deletes the copy and fails. With `dry_run` nothing is written: the answer lists each
//!    placeholder with the places it would go to, never an original value.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use bicraft_model::SemanticModel;
use bicraft_pbix::structural::{DataModelEditor, StructuralData};
use bicraft_vertipaq::CellValue;
use serde_json::{Map, Value, json};

use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::redact_find::{
    Text, is_connection_string, is_placeholder, is_plain_word, is_strong_name, secrets_in,
};
use crate::redact_m::{Secret, Used, classify, secrets, used_names};
use crate::{Session, Source, redact_patch};

/// Shorter values are replaced at their places only, and not searched for in the written bytes
/// (they would match by chance).
const MIN_SUBSTRING: usize = 4;
/// Most distinct values collected (secrets) or data values replaced.
const MAX_VALUES: usize = 5_000_000;
/// Most files of a project read or checked.
const MAX_PROJECT_FILES: usize = 100_000;
/// Deepest JSON kept inside a JSON string that is opened.
const MAX_NESTED_JSON: usize = 6;
/// Most places listed for one placeholder.
const MAX_PLACES: usize = 20;
/// Largest project file patched (as a project's reader caps it).
const MAX_TEXT_FILE: u64 = 512 << 20;

/// Properties whose strings are redacted whatever they hold, with the kind of their values.
const PROPERTY_KINDS: &[(&str, &str)] = &[
    ("connectionstring", "connection"),
    ("server", "server"),
    ("database", "database"),
    ("pbimodeldatabasename", "database"),
    ("url", ""),
    ("path", ""),
    ("account", "server"),
    ("domain", "server"),
    ("username", "credential"),
    ("password", "credential"),
    ("credential", "credential"),
    ("credentials", "credential"),
    ("membername", "account"),
    ("memberid", "account"),
];
/// Fields of a data source's credential that say how it signs in, not with what.
const CREDENTIAL_SETTINGS: &[&str] = &[
    "authenticationkind",
    "kind",
    "encryptconnection",
    "privacysetting",
    "$schema",
];
/// Report properties that name a field or an object: a data value never stands there.
const REFERENCE_KEYS: &[&str] = &[
    "Entity",
    "Property",
    "queryRef",
    "nativeQueryRef",
    "name",
    "Name",
    "Hierarchy",
    "Level",
    "visualType",
    "type",
];

/// Report properties that hold a field, not a value.
const FIELD_KEYS: &[&str] = &[
    "Column",
    "Measure",
    "Aggregation",
    "HierarchyLevel",
    "SourceRef",
    "ThemeDataColor",
];

/// Whose strings are read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Doc {
    /// The model or a part that holds connections: `server`, `database`… are properties of a
    /// data source.
    Model,
    /// A report or another document, where only credentials are known by their name.
    Report,
}

/// Where a placeholder goes.
#[derive(Default)]
struct Places {
    count: usize,
    places: Vec<String>,
}

/// The collected values and their placeholders.
#[derive(Default)]
struct Redactor {
    /// value → placeholder, replaced wherever the value is met.
    map: HashMap<String, String>,
    /// value → placeholder, replaced at the value's own places only (a source's argument, a
    /// credential's property): short values, navigated names, values a name of the model holds.
    local: HashMap<String, String>,
    /// values by length, longest first (rebuilt before replacing).
    ordered: Vec<String>,
    counters: HashMap<&'static str, usize>,
    by_kind: Vec<(&'static str, String)>,
    /// data values (whole strings only).
    data: HashMap<String, String>,
    /// The steps and parameters the data sources read their address from.
    used: Used,
    /// The names of the model's objects.
    names: std::collections::HashSet<String>,
    /// Where each placeholder went, while a file is being rewritten.
    log: RefCell<BTreeMap<String, Places>>,
    /// The place being rewritten; empty: not logged.
    at: RefCell<String>,
}

impl Redactor {
    fn placeholder(&mut self, v: &str, kind: &'static str) -> String {
        let n = self.counters.entry(kind).or_insert(0);
        *n += 1;
        let ph = match kind {
            "server" => format!("server_{n}.redacted.invalid"),
            "url" => format!("https://redacted.invalid/url_{n}"),
            "account" => format!("account_{n}@redacted.invalid"),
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
            "database" | "connection" | "credential" | "schema" | "item" => format!("{kind}_{n}"),
            _ => format!("text_{n}"),
        };
        self.by_kind.push((kind, ph.clone()));
        ph
    }

    /// Collects a value; an empty `kind` is told from its content.
    fn add(&mut self, value: &str, kind: &'static str, local: bool) {
        let v = value.trim();
        if is_plain_word(v)
            || self.map.contains_key(v)
            || self.map.len().saturating_add(self.local.len()) >= MAX_VALUES
            || is_placeholder(v)
        {
            return;
        }
        let local = local || v.len() < MIN_SUBSTRING;
        if let Some(ph) = self.local.get(v) {
            // met as a navigated name first: now it goes everywhere, with the same placeholder
            if !local {
                let ph = ph.clone();
                self.local.remove(v);
                self.map.insert(v.to_string(), ph);
            }
            return;
        }
        let kind = if kind.is_empty() { classify(v, None) } else { kind };
        let ph = self.placeholder(v, kind);
        if local { &mut self.local } else { &mut self.map }.insert(v.to_string(), ph);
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

    /// Ends the collection: a value the name of a model object holds is kept to its places, so
    /// that a table named like its database keeps its name.
    fn freeze(&mut self, model: Option<&SemanticModel>) {
        if let Some(m) = model {
            self.names = model_names(m);
        }
        let mut all: Vec<&str> = self.names.iter().map(String::as_str).collect();
        all.sort_unstable();
        let all = all.join("\n");
        let shared: Vec<String> = self
            .map
            .iter()
            .filter(|(k, _)| {
                !crate::redact_find::is_url(k)
                    && !crate::redact_find::is_path(k)
                    && !is_connection_string(k)
                    && all.contains(k.as_str())
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in shared {
            if let Some(p) = self.map.remove(&k) {
                self.local.insert(k, p);
            }
        }
        let mut v: Vec<String> = self.map.keys().cloned().collect();
        v.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        self.ordered = v;
    }

    /// Logs that `placeholder` goes to the current place `n` times.
    fn note(&self, placeholder: &str, n: usize) {
        let at = self.at.borrow();
        if at.is_empty() || n == 0 {
            return;
        }
        let mut log = self.log.borrow_mut();
        let e = log.entry(placeholder.to_string()).or_default();
        e.count = e.count.saturating_add(n);
        if e.places.len() < MAX_PLACES && !e.places.contains(&*at) {
            e.places.push(at.clone());
        }
    }

    /// Runs `f` with `at` as the place logged.
    fn placed<T>(&self, at: &str, f: impl FnOnce() -> T) -> T {
        let before = self.at.replace(at.to_string());
        let out = f();
        self.at.replace(before);
        out
    }

    /// The placeholder of a value at one of its own places.
    fn whole(&self, s: &str) -> Option<&String> {
        let v = s.trim();
        let ph = self.map.get(v).or_else(|| self.local.get(v))?;
        self.note(ph, 1);
        Some(ph)
    }

    /// `s` with every collected value replaced.
    fn text(&self, s: &str) -> String {
        if s.len() < MIN_SUBSTRING {
            return s.to_string();
        }
        if let Some(p) = self.map.get(s) {
            self.note(p, 1);
            return p.clone();
        }
        let mut out = s.to_string();
        for k in &self.ordered {
            if k.len() > out.len() {
                continue;
            }
            let Some(p) = self.map.get(k) else { continue };
            let n = out.matches(k.as_str()).count();
            if n > 0 {
                out = out.replace(k.as_str(), p);
                self.note(p, n);
            }
            // the spellings of a value inside JSON text and inside an M or DAX literal
            for (k, p) in [
                (escaped(k), escaped(p)),
                (k.replace('"', "\"\""), p.replace('"', "\"\"")),
            ] {
                if k.len() >= MIN_SUBSTRING && out.contains(k.as_str()) && !self.map.contains_key(&k) {
                    let n = out.matches(k.as_str()).count();
                    out = out.replace(k.as_str(), &p);
                    self.note(&p.replace("\\\\", "\\"), n);
                }
            }
        }
        out
    }

    /// The placeholder of a stored data value, or of a report's literal of one (`'value'`).
    fn data_text(&self, s: &str, key: &str) -> Option<String> {
        if self.data.is_empty() {
            return None;
        }
        if let Some(inner) = s.strip_prefix('\'').and_then(|x| x.strip_suffix('\''))
            && let Some(p) = self.data.get(&inner.replace("''", "'"))
        {
            return Some(format!("'{p}'"));
        }
        if REFERENCE_KEYS.contains(&key) || self.names.contains(s) {
            return None;
        }
        self.data.get(s).cloned()
    }

    /// `v` with its values replaced; `path`: where it is, for the log.
    fn walk(&self, doc: Doc, v: &mut Value, key: &str, secret: bool, path: &mut Vec<String>, nested: usize) {
        match v {
            Value::String(s) => {
                let at = || path.join(".");
                let base = self.at.borrow().clone();
                let place = match (base.is_empty(), path.is_empty()) {
                    (true, _) => String::new(),
                    (false, true) => base,
                    (false, false) => format!("{base}: {}", at()),
                };
                *s = self.placed(&place, || self.string(doc, s, key, secret, nested));
            }
            Value::Array(a) => {
                for (i, x) in a.iter_mut().enumerate() {
                    path.push(self.label(x, i));
                    self.walk(doc, x, key, secret, path, nested);
                    path.pop();
                }
            }
            Value::Object(o) => {
                // an annotation or a setting: its name says what its value is
                let named = named_credential(o);
                for (k, x) in o.iter_mut() {
                    if k == "$schema" {
                        continue;
                    }
                    let inner = kind_inside(doc, k, secret.then_some(""), named).is_some();
                    path.push(k.clone());
                    self.walk(doc, x, k, inner, path, nested);
                    path.pop();
                }
            }
            _ => {}
        }
    }

    /// How an item of a list is named in the log: by its name when it has one, redacted too.
    fn label(&self, x: &Value, i: usize) -> String {
        let name = ["displayName", "name"]
            .iter()
            .find_map(|k| x.get(*k).and_then(Value::as_str))
            .filter(|n| n.len() <= 100);
        match name {
            Some(n) => format!("[{}]", self.placed("", || self.text(n))),
            None => format!("[{i}]"),
        }
    }

    /// One string of a document.
    fn string(&self, doc: Doc, s: &str, key: &str, secret: bool, nested: usize) -> String {
        if secret {
            if let Some(p) = self.whole(s) {
                return p.clone();
            }
            // a report's text literal
            if let Some(inner) = literal(s)
                && let Some(p) = self.whole(&inner)
            {
                return format!("'{}'", p.replace('\'', "''"));
            }
        }
        if nested < MAX_NESTED_JSON
            && let Some(old) = nested_json(s)
        {
            let mut new = old.clone();
            let at = self.at.borrow().clone();
            self.placed(&at, || {
                self.walk(doc, &mut new, key, secret, &mut Vec::new(), nested + 1);
            });
            if new == old {
                return s.to_string();
            }
            return redact_patch::json(s, &old, &new)
                .or_else(|| serde_json::to_string(&new).ok())
                .unwrap_or_default();
        }
        if doc == Doc::Report
            && let Some(p) = self.data_text(s, key)
        {
            return p;
        }
        self.text(s)
    }

    /// Collects the secrets of a document's strings.
    fn collect(
        &mut self,
        doc: Doc,
        v: &Value,
        key: &str,
        kind: Option<&'static str>,
        nested: usize,
        depth: usize,
    ) {
        if depth > 200 {
            return;
        }
        match v {
            Value::String(s) => {
                if let Some(kind) = kind {
                    // a report's literal: its text; a number or a column is no credential
                    let text = literal(s);
                    let v = text.as_deref().unwrap_or(s);
                    if doc == Doc::Model || text.is_some() || key != "Value" {
                        let by_content = kind.is_empty() || is_connection_string(v);
                        self.add(v, if by_content { "" } else { kind }, false);
                    }
                    return;
                }
                if nested < MAX_NESTED_JSON
                    && let Some(inner) = nested_json(s)
                {
                    self.collect(doc, &inner, key, None, nested + 1, depth + 1);
                    return;
                }
                let how = if key.to_ascii_lowercase().ends_with("expression") {
                    Text::Code
                } else {
                    Text::Plain
                };
                let s = literal(s).unwrap_or_else(|| s.clone());
                for (v, kind) in secrets_in(&s, how) {
                    self.add(&v, kind, false);
                }
            }
            Value::Array(a) => {
                for x in a {
                    self.collect(doc, x, key, kind, nested, depth + 1);
                }
            }
            Value::Object(o) => {
                let named = named_credential(o);
                for (k, x) in o {
                    if k == "$schema" {
                        continue;
                    }
                    let inner = kind_inside(doc, k, kind, named);
                    self.collect(doc, x, k, inner, nested, depth + 1);
                }
            }
            _ => {}
        }
    }

    /// Collects a query's secrets by their place, then by content its comments and texts.
    fn collect_m(&mut self, expr: &str, own: Option<&str>) {
        for s in secrets(expr, own, &self.used).unwrap_or_default() {
            self.add(&s.value, s.kind, s.local);
        }
        let limits = bicraft_data::Limits::default();
        if let Ok((lits, _)) = bicraft_data::m::scan::text_literals(expr, &limits) {
            for l in &lits {
                for (v, kind) in secrets_in(&l.value, Text::Plain) {
                    self.add(&v, kind, false);
                }
            }
        }
        for (v, kind) in secrets_in(expr, Text::Code) {
            self.add(&v, kind, false);
        }
        for n in crate::redact_m::sql_literals(expr).into_values().flatten() {
            // as a navigated name: a schema or an item at its places only
            self.add(&n.name, n.kind, matches!(n.kind, "schema" | "item"));
        }
        // an older version of the query, kept in a comment
        for c in bicraft_data::m::scan::comments(expr, &limits) {
            for s in secrets(&c, None, &self.used).unwrap_or_default() {
                if !s.local && s.value.len() >= MIN_SUBSTRING {
                    self.add(&s.value, s.kind, false);
                }
            }
            for (v, kind) in secrets_in(&c, Text::Plain) {
                self.add(&v, kind, false);
            }
        }
    }

    /// `expr` with its secrets replaced: the literals at their places, then every value.
    fn m(&self, expr: &str, own: Option<&str>) -> String {
        let limits = bicraft_data::Limits::default();
        let by_place: HashMap<(usize, usize), Secret> = secrets(expr, own, &self.used)
            .unwrap_or_default()
            .into_iter()
            .map(|s| (s.span, s))
            .collect();
        let sql = crate::redact_m::sql_literals(expr);
        let mut edits = Vec::new();
        if let Ok((lits, _)) = bicraft_data::m::scan::text_literals(expr, &limits) {
            for l in lits {
                let new = match by_place.get(&l.span).and_then(|s| self.whole(&s.value)) {
                    Some(p) => p.clone(),
                    None => match sql.get(&l.span) {
                        Some(names) => self.text(&self.sql(&l.value, names)),
                        None => self.text(&l.value),
                    },
                };
                if new != l.value {
                    edits.push((l.span, bicraft_data::m::sources::text_literal(&new)));
                }
            }
        }
        // the comments and quoted names
        self.text(&splice(expr, edits).unwrap_or_else(|| expr.to_string()))
    }

    /// `sql` with the names it reads from replaced at their places.
    fn sql(&self, sql: &str, names: &[crate::redact_sql::SqlName]) -> String {
        let mut edits = Vec::new();
        for n in names {
            let Some(p) = self.whole(&n.name) else { continue };
            // a server's placeholder has dots: a bare word needs quotes
            let (open, close) = match n.quotes {
                Some((o, c)) => (o.to_string(), c.to_string()),
                None if p.contains(|c: char| !(c.is_alphanumeric() || c == '_')) => {
                    ("\"".into(), "\"".into())
                }
                None => Default::default(),
            };
            edits.push((n.span, format!("{open}{p}{close}")));
        }
        splice(sql, edits).unwrap_or_else(|| sql.to_string())
    }

    fn collect_model(&mut self, m: &SemanticModel) {
        let queries = m_texts(m);
        for _ in 0..8 {
            let mut more = false;
            for (own, e) in &queries {
                more |= used_names(e, *own, &mut self.used);
            }
            if !more {
                break;
            }
        }
        for (own, e) in &queries {
            self.collect_m(e, *own);
        }
        if let Ok(v) = serde_json::to_value(m) {
            self.collect(Doc::Model, &v, "", None, 0, 0);
        }
    }
}

/// The M texts of the model, a shared expression with its name.
fn m_texts(m: &SemanticModel) -> Vec<(Option<&str>, std::borrow::Cow<'_, str>)> {
    let expressions = m
        .expressions
        .iter()
        .map(|e| (Some(e.name.as_str()), e.expression.as_str().into()));
    let partitions = m
        .tables
        .iter()
        .flat_map(|t| &t.partitions)
        .filter(|p| crate::mquery::is_m(&p.source_type))
        .filter_map(|p| Some((None, p.expression.as_deref()?.into())));
    // (a table whose refresh policy was applied has its query there)
    let policies = m.tables.iter().flat_map(crate::refresh_policy::own_texts);
    let policies = policies.map(|(_, text)| (None, text.into()));
    expressions.chain(partitions).chain(policies).collect()
}

/// The names of the model's objects that formulas, queries and visuals refer to.
fn model_names(m: &SemanticModel) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    for t in &m.tables {
        out.insert(t.name.clone());
        out.extend(t.columns.iter().map(|c| c.name.clone()));
        out.extend(t.columns.iter().filter_map(|c| c.source_column.clone()));
        out.extend(t.measures.iter().map(|x| x.name.clone()));
        for h in t
            .extra
            .get("hierarchies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let levels = h.get("levels").and_then(Value::as_array).into_iter().flatten();
            out.extend(
                std::iter::once(h)
                    .chain(levels)
                    .filter_map(|x| x.get("name")?.as_str().map(str::to_string)),
            );
        }
    }
    out.extend(m.expressions.iter().map(|e| e.name.clone()));
    out.extend(m.roles.iter().map(|r| r.name.clone()));
    out
}

/// The kind of what property `k` holds, when its name says it is a secret.
fn property(doc: Doc, k: &str) -> Option<&'static str> {
    let l = k.to_ascii_lowercase();
    if doc == Doc::Model
        && let Some((_, kind)) = PROPERTY_KINDS.iter().find(|(p, _)| *p == l)
    {
        return Some(kind);
    }
    (is_strong_name(k) && !is_setting(k)).then_some("credential")
}

/// The kind of the secret property `k` holds, in an object that is itself (part of) a secret of
/// kind `kind`; `named`: the object is a name and a value, and the name is a credential's.
fn kind_inside(doc: Doc, k: &str, kind: Option<&'static str>, named: bool) -> Option<&'static str> {
    if let Some(p) = property(doc, k) {
        return Some(p);
    }
    if named && k.eq_ignore_ascii_case("value") {
        return Some("credential");
    }
    // how a source signs in; in a report, the names of fields beside a property's value
    let other =
        is_setting(k) || (doc == Doc::Report && (REFERENCE_KEYS.contains(&k) || FIELD_KEYS.contains(&k)));
    if other { None } else { kind }
}

fn is_setting(k: &str) -> bool {
    CREDENTIAL_SETTINGS.iter().any(|s| k.eq_ignore_ascii_case(s))
}

/// Whether an object is a name and a value whose name is a credential's (an annotation, an
/// extended property, a custom visual's setting).
fn named_credential(o: &Map<String, Value>) -> bool {
    ["name", "Name", "key", "propertyName"]
        .iter()
        .find_map(|k| o.get(*k).and_then(Value::as_str))
        .is_some_and(is_strong_name)
}

/// The text of a report's text literal (`'it''s'`).
fn literal(s: &str) -> Option<String> {
    let inner = s.strip_prefix('\'')?.strip_suffix('\'')?;
    Some(inner.replace("''", "'"))
}

/// JSON kept inside a string: an object or an array.
fn nested_json(s: &str) -> Option<Value> {
    let t = s.trim_start_matches('\u{feff}').trim_start();
    if !(t.starts_with('{') || t.starts_with('[')) || t.len() < 4 {
        return None;
    }
    serde_json::from_str(t).ok()
}

/// A value as a JSON text spells it, without its quotes.
fn escaped(s: &str) -> String {
    let t = serde_json::to_string(s).unwrap_or_default();
    t.get(1..t.len().saturating_sub(1))
        .unwrap_or_default()
        .to_string()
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
        crate::refresh_policy::each_text(t, |_, text| {
            if let Some(new) = f(text)? {
                *text = new;
            }
            Ok::<(), String>(())
        })?;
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

/// Collects the values of a `DataMashup`: its section documents as the model's queries, then
/// its permissions, its metadata and its other text parts.
fn collect_mashup(r: &mut Redactor, bytes: &[u8]) -> Result<(), String> {
    let docs = mashup_m_documents(bytes)?;
    for _ in 0..8 {
        let mut more = false;
        for d in &docs {
            more |= used_names(d.trim_start_matches('\u{feff}'), None, &mut r.used);
        }
        if !more {
            break;
        }
    }
    for d in &docs {
        r.collect_m(d.trim_start_matches('\u{feff}'), None);
    }
    walk_mashup(bytes, &mut |name, data| {
        if !is_m_part(name) {
            collect_part(r, Doc::Model, name, data);
        }
        Ok(None)
    })?;
    Ok(())
}

/// The `DataMashup` part with its queries, settings and metadata redacted: the literals at
/// their places, with `data` the literal data, then every collected value.
fn redact_mashup(r: &mut Redactor, bytes: &[u8], data: bool) -> Result<Vec<u8>, String> {
    let new = walk_mashup(bytes, &mut |name, part| {
        let at = format!("DataMashup/{name}");
        if is_m_part(name) {
            let (text, enc) = bicraft_opc::decode_text(name, part).map_err(|e| format!("{name}: {e}"))?;
            let mut new = r.placed(&at, || r.m(&text, None));
            if data {
                let limits = bicraft_data::Limits::default();
                match bicraft_data::m::scan::map_literal_data(&new, &limits, &mut |v| {
                    (!keeps_type(v)).then(|| r.data_value(v))
                }) {
                    Ok(Some(x)) => new = x,
                    Err(bicraft_data::Error::InvalidTable(why)) => {
                        return Err(format!(
                            "with data, the DataMashup part's literal data cannot be replaced ({why})"
                        ));
                    }
                    // M the scanner cannot read holds no literal data it could replace
                    Ok(None) | Err(_) => {}
                }
            }
            return Ok((new != text).then(|| bicraft_opc::encode_text(&new, enc)));
        }
        Ok(r.placed(&at, || redact_part(r, Doc::Model, name, part)))
    })
    .map_err(|e| {
        format!("the DataMashup part cannot be redacted ({e}), so its queries would keep their values")
    })?;
    Ok(new.unwrap_or_else(|| bytes.to_vec()))
}

// ---------------------------------------------------------------------------------------------
// The files
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Package,
    Project,
    Bim,
}

fn ext(p: &Path) -> Option<String> {
    p.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
}

/// Whether a part or file is a custom visual's own code and resources: a published program,
/// copied as it is (a visual's settings are in the report).
fn is_visual_code(name: &str) -> bool {
    name.replace('\\', "/")
        .to_ascii_lowercase()
        .split('/')
        .any(|p| p == "customvisuals")
}

/// Parts that name other parts: nothing in them is the author's.
fn is_packaging(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l == "[content_types].xml" || l.ends_with("/[content_types].xml") || l.ends_with(".rels")
}

/// The text of a part or file that holds text.
fn text_part(name: &str, bytes: &[u8]) -> Option<(String, bicraft_opc::Encoding)> {
    let lname = name.replace('\\', "/").to_ascii_lowercase();
    let file = lname.rsplit('/').next().unwrap_or(&lname);
    let texty = match file.rsplit_once('.') {
        // `.platform`
        Some(("", _)) | None => true,
        Some((_, e)) => [
            "json", "xml", "txt", "m", "tmdl", "bim", "pq", "pbir", "pbism", "pbip", "platform", "svg",
            "dax", "md", "csv", "tsv", "yaml", "yml", "html", "css",
        ]
        .contains(&e),
    };
    if !texty {
        return None;
    }
    let (text, enc) = bicraft_opc::decode_text(name, bytes).ok()?;
    (!text.contains('\0')).then_some((text, enc))
}

/// Whose strings a part holds.
fn doc_of(name: &str) -> Doc {
    if name.eq_ignore_ascii_case(bicraft_pbix::CONNECTIONS) {
        Doc::Model
    } else {
        Doc::Report
    }
}

/// Collects the secrets of a text part (JSON through its strings, other text by content).
fn collect_part(r: &mut Redactor, doc: Doc, name: &str, bytes: &[u8]) {
    if is_visual_code(name) || is_packaging(name) {
        return;
    }
    let Some((text, _)) = text_part(name, bytes) else {
        return;
    };
    if let Some(v) = nested_json(&text) {
        r.collect(doc, &v, "", None, 0, 0);
        return;
    }
    let how = if text.trim_start_matches('\u{feff}').trim_start().starts_with('<') {
        Text::Xml
    } else {
        Text::Plain
    };
    for (v, kind) in secrets_in(&text, how) {
        r.add(&v, kind, false);
    }
}

/// A text part with its values replaced and every other byte kept; `None` when nothing changes
/// (or it holds no text).
fn redact_part(r: &Redactor, doc: Doc, name: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    if is_visual_code(name) || is_packaging(name) {
        return None;
    }
    let (text, enc) = text_part(name, bytes)?;
    let new = redact_text(r, doc, &text);
    (new != text).then(|| bicraft_opc::encode_text(&new, enc))
}

fn redact_text(r: &Redactor, doc: Doc, text: &str) -> String {
    let Some(old) = nested_json(text) else {
        return r.text(text);
    };
    let mut new = old.clone();
    r.walk(doc, &mut new, "", false, &mut Vec::new(), 0);
    if new == old {
        return text.to_string();
    }
    redact_patch::json(text, &old, &new)
        .or_else(|| serde_json::to_string(&new).ok())
        .unwrap_or_default()
}

/// The model with its values replaced; `base` names it in the log.
fn redact_whole_model(
    r: &mut Redactor,
    model: &SemanticModel,
    data: bool,
    base: &str,
) -> Result<SemanticModel, String> {
    let mut m = model.clone();
    for e in &mut m.expressions {
        e.expression = r.placed(&format!("{base}: query {}", r.text(&e.name)), || {
            r.m(&e.expression, Some(&e.name))
        });
    }
    for t in &mut m.tables {
        for p in &mut t.partitions {
            if crate::mquery::is_m(&p.source_type)
                && let Some(e) = &mut p.expression
            {
                *e = r.placed(&format!("{base}: query {}", r.text(&t.name)), || r.m(e, None));
            }
        }
        let place = format!("{base}: refresh policy of {}", r.text(&t.name));
        let _ = crate::refresh_policy::each_text::<()>(t, |_, text| {
            *text = r.placed(&place, || r.m(text, None));
            Ok(())
        });
    }
    if data {
        redact_literal_data(r, &mut m)?;
    }
    let mut v = serde_json::to_value(&m).map_err(|e| e.to_string())?;
    r.placed(base, || r.walk(Doc::Model, &mut v, "", false, &mut Vec::new(), 0));
    serde_json::from_value(v).map_err(|e| format!("internal: the redacted model does not read back: {e}"))
}

/// The model with its connection strings, credentials, server and database names, paths, URLs
/// and navigated names replaced (the model only, stored data untouched): what
/// `model.document {m_source: "redact"}` documents.
pub(crate) fn redact_model(model: &SemanticModel) -> Result<SemanticModel, String> {
    let mut r = Redactor::default();
    r.collect_model(model);
    r.freeze(Some(model));
    redact_whole_model(&mut r, model, false, "")
}

/// The expressions of a model that changed: old text → new text.
fn changed_expressions(old: &SemanticModel, new: &SemanticModel) -> HashMap<String, String> {
    fn texts(m: &SemanticModel) -> Vec<&str> {
        let mut out: Vec<&str> = m.expressions.iter().map(|e| e.expression.as_str()).collect();
        for t in &m.tables {
            out.extend(
                t.partitions
                    .iter()
                    .map(|p| p.expression.as_deref().unwrap_or_default()),
            );
            out.extend(t.measures.iter().map(|x| x.expression.as_str()));
            out.extend(
                t.columns
                    .iter()
                    .map(|c| c.expression.as_deref().unwrap_or_default()),
            );
        }
        out
    }
    texts(old)
        .into_iter()
        .zip(texts(new))
        .filter(|(a, b)| a != b)
        .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
        .collect()
}

/// Puts the changed expressions into a TMSL document, where an expression is a text or a list of
/// lines.
fn put_expressions(v: &mut Value, changed: &HashMap<String, String>, depth: usize) {
    if depth > 200 {
        return;
    }
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| put_expressions(x, changed, depth + 1)),
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                if k != "expression" {
                    put_expressions(x, changed, depth + 1);
                    continue;
                }
                match x {
                    Value::String(s) => {
                        if let Some(new) = changed.get(s.trim()) {
                            *s = new.clone();
                        }
                    }
                    Value::Array(lines) => {
                        let text: Vec<&str> = lines.iter().filter_map(Value::as_str).collect();
                        if let Some(new) = changed.get(text.join("\n").trim()) {
                            let new: Vec<&str> = new.split('\n').collect();
                            // blank lines around the text were trimmed for the comparison
                            let skip = text.iter().take_while(|l| l.trim().is_empty()).count();
                            if new.len() + skip <= lines.len() {
                                for (l, n) in lines.iter_mut().skip(skip).zip(&new) {
                                    *l = json!(n);
                                }
                            } else {
                                *lines = new.iter().map(|n| json!(n)).collect();
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// A TMSL text (a model.bim, a PBIT's `DataModelSchema`) redacted in place. When the text in
/// place does not read as the redacted model, it is written again whole (`false`).
fn redact_tmsl(r: &Redactor, text: &str, old: &SemanticModel, new: &SemanticModel) -> (String, bool) {
    if old == new {
        return (text.to_string(), true);
    }
    let patched = nested_json(text).and_then(|before| {
        let mut after = before.clone();
        put_expressions(&mut after, &changed_expressions(old, new), 0);
        r.walk(Doc::Model, &mut after, "", false, &mut Vec::new(), 0);
        redact_patch::json(text, &before, &after)
    });
    match patched {
        Some(t) if bicraft_tmsl::read(t.trim_start_matches('\u{feff}')).is_ok_and(|m| m == *new) => (t, true),
        _ => (bicraft_tmsl::write(new), false),
    }
}

/// One file of a project.
struct ProjectFile {
    from: PathBuf,
    /// Relative to the project's folder, with `/`.
    rel: String,
    /// Its text, when it holds text.
    text: Option<(String, bicraft_opc::Encoding)>,
}

/// The files of a project to copy: its `.pbip` and its two folders without their `.pbi` folders
/// (the machine's settings and the data cache). `Err`: a file that does not read.
fn project_files(
    root: &Path,
    pbip: &Path,
    folders: &[&Path],
    notes: &mut Vec<String>,
) -> Result<Vec<ProjectFile>, String> {
    let mut paths = vec![pbip.to_path_buf()];
    let mut links = 0usize;
    let mut stack: Vec<(PathBuf, usize)> = folders.iter().map(|f| (f.to_path_buf(), 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        if depth > 32 {
            return Err(format!("{}: folders nested too deep", dir.display()));
        }
        let entries = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for e in entries {
            let e = e.map_err(|e| format!("{}: {e}", dir.display()))?;
            let kind = e.file_type().map_err(|x| format!("{}: {x}", dir.display()))?;
            if kind.is_symlink() {
                links += 1;
            } else if kind.is_dir() {
                if !e.file_name().eq_ignore_ascii_case(".pbi") {
                    stack.push((e.path(), depth + 1));
                }
            } else {
                paths.push(e.path());
            }
            if paths.len() > MAX_PROJECT_FILES {
                return Err(format!("the project holds more than {MAX_PROJECT_FILES} files"));
            }
        }
    }
    if links > 0 {
        notes.push(format!("{links} links to other files or folders were not copied"));
    }
    paths.sort();
    let mut out = Vec::with_capacity(paths.len());
    for from in paths {
        let rel = from
            .strip_prefix(root)
            .map_err(|_| format!("{}: outside the project's folder", from.display()))?
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let len = std::fs::metadata(&from)
            .map_err(|e| format!("{}: {e}", from.display()))?
            .len();
        // what is no text is copied by the system; one byte tells
        let probe = text_part(&rel, b" ").is_some();
        if probe && len > MAX_TEXT_FILE {
            return Err(format!("{}: too large to be redacted", from.display()));
        }
        let text = if probe {
            let bytes = std::fs::read(&from).map_err(|e| format!("{}: {e}", from.display()))?;
            text_part(&rel, &bytes)
        } else {
            None
        };
        out.push(ProjectFile { from, rel, text });
    }
    Ok(out)
}

/// A project's own references to its folders, when the copy has another name: the `.pbip`'s
/// artifacts, the report's `byPath`, the items' display names.
fn rename_project(rel: &str, text: &str, old: &str, new: &str) -> String {
    let file = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    if old == new || !(file.ends_with(".pbip") || file == "definition.pbir" || file == ".platform") {
        return text.to_string();
    }
    let Some(before) = nested_json(text) else {
        return text.to_string();
    };
    fn walk(v: &mut Value, key: &str, old: &str, new: &str, depth: usize) {
        match v {
            Value::String(s) => {
                if key == "displayName" && s == old {
                    *s = new.to_string();
                }
                for item in [".Report", ".SemanticModel"] {
                    let from = format!("{old}{item}");
                    if key == "path"
                        && let Some(head) = s.strip_suffix(from.as_str())
                        && (head.is_empty() || head.ends_with('/'))
                    {
                        *s = format!("{head}{new}{item}");
                    }
                }
            }
            Value::Array(a) if depth < 32 => a.iter_mut().for_each(|x| walk(x, key, old, new, depth + 1)),
            Value::Object(o) if depth < 32 => {
                for (k, x) in o.iter_mut() {
                    walk(x, k, old, new, depth + 1);
                }
            }
            _ => {}
        }
    }
    let mut after = before.clone();
    walk(&mut after, "", old, new, 0);
    redact_patch::json(text, &before, &after).unwrap_or_else(|| text.to_string())
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        bicraft_env::files::create_dirs(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    bicraft_env::files::replace(path, bytes)
        .map_err(|e| format!("{}: {}", path.display(), bicraft_env::files::explain(&e)))
}

// ---------------------------------------------------------------------------------------------
// The command
// ---------------------------------------------------------------------------------------------

/// What a run did, for the answer.
#[derive(Default)]
struct Outcome {
    removed: Vec<String>,
    notes: Vec<String>,
    data_values: usize,
}

pub(crate) fn file_redact(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["path", "out", "data", "overwrite", "dry_run"])?;
    let path = str_param(p, "path")?.to_string();
    let data = opt_bool(p, "data")?.unwrap_or(false);
    let overwrite = opt_bool(p, "overwrite")?.unwrap_or(false);
    let dry_run = opt_bool(p, "dry_run")?.unwrap_or(false);
    let out = match opt_str(p, "out")? {
        Some(o) => o.to_string(),
        None if dry_run => String::new(),
        None => return Err("`out` is required (or dry_run: true, which writes nothing)".into()),
    };
    if path.trim().is_empty() || (out.trim().is_empty() && !dry_run) {
        return Err("`path` and `out` must not be empty".into());
    }
    let (pin, pout) = (PathBuf::from(&path), PathBuf::from(&out));
    let kind = match ext(&pin).as_deref() {
        Some(e @ ("pbix" | "pbit" | "bim")) => {
            if !dry_run && ext(&pout).as_deref() != Some(e) {
                return Err(format!("`out` must be a .{e} file, as `path`"));
            }
            if e == "bim" { Kind::Bim } else { Kind::Package }
        }
        Some("pbip") => Kind::Project,
        _ if pin.is_dir() => Kind::Project,
        _ => {
            return Err(
                "`path` must be a .pbix, .pbit, .pbip or model.bim (or a PBIP project folder)".into(),
            );
        }
    };
    if !dry_run {
        if kind == Kind::Project && ext(&pout).as_deref() != Some("pbip") {
            return Err("`out` must be a .pbip path (the new project's name and folder)".into());
        }
        if pin == pout {
            return Err("`out` must differ from `path`".into());
        }
        if kind != Kind::Project && pout.is_dir() {
            return Err(format!("{} is a folder", pout.display()));
        }
        if kind != Kind::Project && pout.exists() && !overwrite {
            return Err(format!(
                "{} already exists; pass \"overwrite\": true to replace it",
                pout.display()
            ));
        }
    }

    let mut private = s.private();
    private.execute("file.open", &json!({"path": path}))?;
    // a thin report has no model of its own: its connection is redacted all the same
    let thin = crate::commands::thin_package(private.source.as_ref()).is_some();
    if private.model.is_none() && !thin {
        return Err(private
            .model_error
            .clone()
            .unwrap_or_else(|| "the file has no model".into()));
    }
    // the paths as the session resolved them (in server mode, under its root)
    let pin = private
        .source
        .as_ref()
        .map_or(pin, |x| crate::commands::source_path(x).to_path_buf());
    let pout = match s.server_config() {
        Some(server) if !dry_run => server.resolve(&out).map_err(|e| e.to_string())?,
        _ => pout,
    };
    let mut r = Redactor::default();
    let mut done = Outcome::default();
    let written = match kind {
        Kind::Package => redact_package(&mut private, &mut r, &pout, data, dry_run, &mut done)?,
        Kind::Project => redact_project(&mut private, &mut r, &pin, &pout, data, dry_run, &mut done)?,
        Kind::Bim => redact_bim(&mut private, &mut r, &pin, &pout, data, dry_run, &mut done)?,
    };
    let scanned = if dry_run {
        0
    } else {
        match check(s, &private, &r, &pout, &written) {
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
        }
    };
    // a value that is only ever a part of a longer one replaced whole goes nowhere by itself
    let log = r.log.borrow();
    let by_kind: Vec<&(&str, String)> = r.by_kind.iter().filter(|(_, p)| log.contains_key(p)).collect();
    let placeholders: Vec<Value> = by_kind
        .iter()
        .map(|(k, p)| {
            let at = log.get(p);
            json!({
                "kind": k,
                "placeholder": p,
                "count": at.map_or(0, |a| a.count),
                // (a property's or a part's own name may hold a value too)
                "places": at.map_or_else(Vec::new, |a| {
                    a.places.iter().map(|x| r.placed("", || r.text(x))).collect::<Vec<_>>()
                }),
            })
        })
        .collect();
    let mut kinds: Map<String, Value> = Map::new();
    for (k, _) in &by_kind {
        let n = kinds.get(*k).and_then(Value::as_u64).unwrap_or(0);
        kinds.insert((*k).to_string(), json!(n + 1));
    }
    let kept = r.local.values().filter(|p| log.contains_key(*p)).count();
    if kept > 0 {
        done.notes.push(format!(
            "{kept} values are short, name a schema or an item, or are also part of a name of the model: they were replaced where they are a source, a credential or navigated to, and the model's names were kept"
        ));
    }
    let mut result = json!({
        "from": path,
        "out": (!dry_run).then(|| pout.display().to_string()),
        "dry_run": dry_run,
        "redacted": by_kind.len(),
        "kinds": kinds,
        "placeholders": placeholders,
        "data": data,
        "data_values": done.data_values,
        "removed_parts": done.removed,
        "notes": done.notes,
    });
    if !dry_run && let Some(o) = result.as_object_mut() {
        o.insert(
            "verified".into(),
            json!({"bytes_scanned": scanned, "survivors": 0}),
        );
    }
    Ok(result)
}

fn redact_package(
    private: &mut Session,
    r: &mut Redactor,
    out: &Path,
    data: bool,
    dry_run: bool,
    done: &mut Outcome,
) -> Result<Vec<PathBuf>, String> {
    let model = private.model.clone();
    let Some(Source::Package { package, .. }) = private.source.as_mut() else {
        return Err("internal: the package went away".into());
    };
    if let Some(m) = &model {
        r.collect_model(m);
    }
    for part in package.parts.iter().filter(|p| !is_data_model(&p.name)) {
        if part.is_deferred() {
            if is_mashup(&part.name) || text_part(&part.name, b" ").is_some() {
                return Err(format!(
                    "the part {} is too large to be read, so it cannot be redacted",
                    part.name
                ));
            }
        } else if is_mashup(&part.name) {
            collect_mashup(r, &part.data).map_err(|e| {
                format!("the DataMashup part cannot be read ({e}), so its queries cannot be redacted")
            })?;
        } else if !part.name.eq_ignore_ascii_case(bicraft_pbix::DATA_MODEL_SCHEMA) {
            collect_part(r, doc_of(&part.name), &part.name, &part.data);
        }
    }
    r.freeze(model.as_ref());

    // the model first: the report's literals of data values need them all
    let new_model = match &model {
        Some(m) => Some(redact_whole_model(r, m, data, "model")?),
        None => None,
    };
    if let (Some(old), Some(new)) = (&model, &new_model) {
        if let Some(part) = package.get(bicraft_pbix::DATA_MODEL_SCHEMA) {
            let (name, stored) = (part.name.clone(), part.stored);
            let (text, enc) = bicraft_opc::decode_text(&part.name, &part.data).map_err(|e| e.to_string())?;
            let (text, in_place) = redact_tmsl(r, &text, old, new);
            if !in_place {
                done.notes.push("the model's text was written again whole".into());
            }
            if old != new {
                package.put(&name, bicraft_opc::encode_text(&text, enc), stored);
            }
            if data {
                done.notes.push(
                    "a PBIT holds no stored data: `data` replaced its queries' literal data only".into(),
                );
            }
        } else if let Some(part) = package.get(bicraft_pbix::DATA_MODEL)
            && (data || old != new)
        {
            if dry_run {
                if data {
                    done.notes
                        .push("the stored text values are not counted without writing the copy".into());
                }
            } else {
                let name = part.name.clone();
                let bytes = part.bytes().map_err(|e| e.to_string())?.into_owned();
                let (bytes, n) = write_data_model(&bytes, new, data, r)?;
                done.data_values = n;
                package.put(&name, bytes, true);
            }
        }
    }
    let mut parts = Vec::with_capacity(package.parts.len());
    let mut sealed = false;
    for mut part in std::mem::take(&mut package.parts) {
        if part.name.eq_ignore_ascii_case(bicraft_pbix::SECURITY_BINDINGS) {
            done.removed.push(part.name.clone());
            sealed = true;
            continue;
        }
        let model_part =
            is_data_model(&part.name) || part.name.eq_ignore_ascii_case(bicraft_pbix::DATA_MODEL_SCHEMA);
        if !model_part && !part.is_deferred() {
            if is_mashup(&part.name) {
                part.data = redact_mashup(r, &part.data, data)?;
            } else if let Some(bytes) = r.placed(&part.name, || {
                redact_part(r, doc_of(&part.name), &part.name, &part.data)
            }) {
                part.data = bytes;
            }
        }
        parts.push(part);
    }
    package.parts = parts;
    if sealed {
        bicraft_pbix::forget_part(package, bicraft_pbix::SECURITY_BINDINGS);
    }
    private.model = new_model;
    if dry_run {
        return Ok(Vec::new());
    }
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        bicraft_env::files::create_dirs(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    crate::save::replace_file_checked(out, package, None, None)?;
    Ok(vec![out.to_path_buf()])
}

fn redact_bim(
    private: &mut Session,
    r: &mut Redactor,
    path: &Path,
    out: &Path,
    data: bool,
    dry_run: bool,
    done: &mut Outcome,
) -> Result<Vec<PathBuf>, String> {
    let model = private.model.clone().ok_or("internal: no model")?;
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (text, enc) = bicraft_opc::decode_text("model.bim", &bytes).map_err(|e| e.to_string())?;
    r.collect_model(&model);
    r.freeze(Some(&model));
    let new = redact_whole_model(r, &model, data, "model")?;
    let (text, in_place) = redact_tmsl(r, &text, &model, &new);
    if !in_place {
        done.notes.push("the model's text was written again whole".into());
    }
    if data {
        done.notes
            .push("a model.bim holds no stored data: `data` replaced its queries' literal data only".into());
    }
    private.model = Some(new);
    if dry_run {
        return Ok(Vec::new());
    }
    write_file(out, &bicraft_opc::encode_text(&text, enc))?;
    Ok(vec![out.to_path_buf()])
}

fn redact_project(
    private: &mut Session,
    r: &mut Redactor,
    path: &Path,
    out: &Path,
    data: bool,
    dry_run: bool,
    done: &mut Outcome,
) -> Result<Vec<PathBuf>, String> {
    let model = private.model.clone().ok_or("internal: no model")?;
    let project = match private.source.as_ref() {
        Some(Source::Project { project, .. }) => project.clone(),
        _ => return Err("internal: the project went away".into()),
    };
    let model_dir = project.semantic_model.clone().ok_or("the project has no model")?;
    let stem = |p: &Path| {
        p.file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string()
    };
    let old_name = stem(&model_dir);
    // (from the project's folder, as its other files: `sales.pbip` alone names `./sales.pbip`)
    let pbip = match path.file_name() {
        Some(name) if ext(path).as_deref() == Some("pbip") => project.root.join(name),
        _ => project.root.join(format!("{old_name}.pbip")),
    };
    if !pbip.is_file() {
        return Err(format!(
            "the project has no {old_name}.pbip file: save it as a project first (file.save_as)"
        ));
    }
    let mut folders = vec![model_dir.as_path()];
    folders.extend(project.report.as_deref());
    let files = project_files(&project.root, &pbip, &folders, &mut done.notes)?;
    let model_text = |rel: &str| {
        let l = rel.to_ascii_lowercase();
        l.ends_with(".tmdl") || l.ends_with("/model.bim")
    };

    r.collect_model(&model);
    for f in &files {
        let Some((text, _)) = &f.text else { continue };
        if is_visual_code(&f.rel) {
            continue;
        }
        if f.rel.to_ascii_lowercase().ends_with(".tmdl") {
            // what the model does not carry: the comments
            for (v, kind) in secrets_in(text, Text::Code) {
                r.add(&v, kind, false);
            }
        } else if !model_text(&f.rel) {
            collect_part(r, Doc::Report, &f.rel, text.as_bytes());
        }
        // a report on a published model: its connection
        if f.rel.to_ascii_lowercase().ends_with("definition.pbir")
            && let Some(v) = nested_json(text)
            && let Some(c) = v.get("datasetReference").and_then(|d| d.get("byConnection"))
        {
            r.collect(Doc::Model, c, "", None, 0, 0);
        }
    }
    r.freeze(Some(&model));
    let new = redact_whole_model(r, &model, data, "model")?;

    // the model's files, before the stored values are known: a table's name is not data
    let changed = changed_expressions(&model, &new);
    // the model's own places are logged; a file's place is said for what only its comments hold
    let logged = r.log.take();
    let mut texts: Vec<Option<String>> = files
        .iter()
        .map(|f| {
            let (text, _) = f.text.as_ref().filter(|_| model != new && model_text(&f.rel))?;
            Some(if f.rel.to_ascii_lowercase().ends_with(".tmdl") {
                redact_patch::tmdl(text, &changed, &mut |n, line| {
                    r.placed(&format!("{}: line {n}", f.rel), || tmdl_line(r, line))
                })
            } else {
                redact_tmsl(r, text, &model, &new).0
            })
        })
        .collect();
    {
        let mut log = r.log.borrow_mut();
        log.extend(logged);
    }
    // written in place, the files must read as the redacted model; else the model is written again
    let mut whole: Vec<(String, String)> = Vec::new();
    if model != new && project.model_format == bicraft_pbip::ModelFormat::Tmdl {
        let prefix = format!("{}/definition/", file_name(&model_dir));
        let docs: Vec<(String, String)> = files
            .iter()
            .zip(&texts)
            .filter_map(|(f, t)| {
                let rel = f.rel.strip_prefix(&prefix)?;
                let text = t.clone().or_else(|| f.text.as_ref().map(|(t, _)| t.clone()))?;
                rel.to_ascii_lowercase()
                    .ends_with(".tmdl")
                    .then(|| (rel.to_string(), text))
            })
            .collect();
        if !bicraft_tmdl::read_documents(&docs).is_ok_and(|m| m == new) {
            done.notes.push(
                "the model's TMDL files were written again whole: a value could not be replaced in place"
                    .into(),
            );
            whole = bicraft_tmdl::write_documents(&new)
                .into_iter()
                .map(|(rel, text)| (format!("{prefix}{rel}"), text))
                .collect();
        }
    }

    let mut cache = None;
    if !dry_run {
        match bicraft_pbip::read_cache_abf(&project)
            .map_err(|e| e.to_string())
            .and_then(|c| c.map(|c| project_cache(&c, &new, data, r)).transpose())
        {
            Ok(Some((bytes, n))) => {
                done.data_values = n;
                cache = Some(bytes);
                done.notes.push(
                    "the copy's .pbi folder holds only cache.abf, rebuilt from the redacted model: local \
                     settings and editor state are not copied"
                        .into(),
                );
            }
            Ok(None) => {
                done.notes
                    .push("the source has no .pbi/cache.abf: the copy holds no data".into());
                if data {
                    done.notes
                        .push("`data` replaced the queries' literal data only".into());
                }
            }
            Err(e) => done.notes.push(format!(
                "no .pbi/cache.abf was written ({e}): the copy holds no data until it is refreshed"
            )),
        }
    } else if data {
        done.notes
            .push("the stored text values are not counted without writing the copy".into());
    }

    // the other files
    for (f, slot) in files.iter().zip(&mut texts) {
        if let Some((text, _)) = f
            .text
            .as_ref()
            .filter(|_| !model_text(&f.rel) && !is_visual_code(&f.rel))
        {
            *slot = Some(r.placed(&f.rel, || redact_text(r, Doc::Report, text)));
        }
    }
    private.model = Some(new);
    if dry_run {
        return Ok(Vec::new());
    }
    let (dir, name) = crate::convert::project_target(out)?;
    crate::save::check_project_free(&dir, &name)?;
    let written = vec![
        dir.join(format!("{name}.pbip")),
        dir.join(format!("{name}.SemanticModel")),
        dir.join(format!("{name}.Report")),
    ];
    let renamed = |rel: &str| -> PathBuf {
        let (top, rest) = rel.split_once('/').map_or((rel, None), |(t, r)| (t, Some(r)));
        let lower = top.to_ascii_lowercase();
        let suffix = [".pbip", ".SemanticModel", ".Report"]
            .into_iter()
            .find(|s| lower.ends_with(&s.to_ascii_lowercase()));
        let top = suffix.map_or_else(|| top.to_string(), |s| format!("{name}{s}"));
        rest.map_or_else(|| dir.join(&top), |r| dir.join(&top).join(r))
    };
    let fill = || -> Result<(), String> {
        let definition = format!("{}/definition/", file_name(&model_dir));
        for (f, new_text) in files.iter().zip(&texts) {
            let to = renamed(&f.rel);
            if !whole.is_empty()
                && f.rel.starts_with(&definition)
                && f.rel.to_ascii_lowercase().ends_with(".tmdl")
            {
                continue;
            }
            match (&f.text, new_text) {
                (Some((old, enc)), text) => {
                    let text = rename_project(&f.rel, text.as_ref().unwrap_or(old), &old_name, &name);
                    write_file(&to, &bicraft_opc::encode_text(&text, *enc))?;
                }
                (None, _) => {
                    if let Some(d) = to.parent() {
                        bicraft_env::files::create_dirs(d).map_err(|e| format!("{}: {e}", d.display()))?;
                    }
                    bicraft_env::files::copy(&f.from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
                }
            }
        }
        for (rel, text) in &whole {
            write_file(&renamed(rel), text.as_bytes())?;
        }
        if let Some(bytes) = &cache {
            let project = bicraft_pbip::locate(out).map_err(|e| e.to_string())?;
            bicraft_pbip::write_cache_abf(&project, bytes)
                .map_err(|e| format!("the copy's .pbi/cache.abf cannot be written: {e}"))?;
        }
        Ok(())
    };
    if let Err(e) = fill() {
        for w in &written {
            let _ = if w.is_dir() {
                std::fs::remove_dir_all(w)
            } else {
                std::fs::remove_file(w)
            };
        }
        return Err(format!("the copy could not be written (nothing was kept): {e}"));
    }
    Ok(written)
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string()
}

/// A TMDL line outside the changed expressions: a property of a data source whole, any other
/// by content.
fn tmdl_line(r: &Redactor, line: &str) -> String {
    if let Some((key, value)) = line.split_once(':')
        && property(Doc::Model, key.trim()).is_some()
    {
        let v = value.trim();
        let bare = v.strip_prefix('"').and_then(|x| x.strip_suffix('"')).unwrap_or(v);
        if let Some(p) = r.whole(&bare.replace("\"\"", "\"")) {
            let at = value.find(bare).unwrap_or(0);
            return format!(
                "{key}:{}{p}{}",
                value.get(..at).unwrap_or_default(),
                value.get(at + bare.len()..).unwrap_or_default()
            );
        }
    }
    r.text(line)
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
        Some(Source::Package { path, .. } | Source::Project { path, .. } | Source::Bim { path }) => {
            path.clone()
        }
        None => return Err("the file is not saved yet: save it, then redact a copy".into()),
    };
    let ext = match ext(&from).as_deref() {
        Some(e @ ("pbix" | "pbit" | "bim")) => e.to_string(),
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
    run().map_err(|e| hide(&e))
}

fn is_data_model(name: &str) -> bool {
    name.eq_ignore_ascii_case(bicraft_pbix::DATA_MODEL)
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
    let mut g = crate::pbix_struct::gather(
        &changes,
        model,
        &editor,
        crate::pbix_struct::Stored::Bytes(bytes),
        &ld,
    )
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
        .into_refreshed(&g.model, g.data, &g.partitions, &refresh, None)
        .map_err(|e| e.to_string())?;
    Ok((out, r.data.len()))
}

// ---------------------------------------------------------------------------------------------
// The check of the written copy
// ---------------------------------------------------------------------------------------------

/// Whether two JSON values differ by their strings only.
fn same_shape(a: &Value, b: &Value, depth: usize) -> bool {
    if depth > 200 {
        return true;
    }
    match (a, b) {
        (Value::String(_), Value::String(_)) => true,
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_shape(a, b, depth + 1))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, x)| b.get(k).is_some_and(|y| same_shape(x, y, depth + 1)))
        }
        (a, b) => a == b,
    }
}

/// The objects of a model, by name.
fn outline(m: &SemanticModel) -> Vec<String> {
    let mut out: Vec<String> = m.expressions.iter().map(|e| format!("q {}", e.name)).collect();
    for t in &m.tables {
        out.push(format!("t {}", t.name));
        out.extend(
            t.columns
                .iter()
                .filter(|c| !c.is_row_number())
                .map(|c| format!("c {}", c.name)),
        );
        out.extend(
            t.measures
                .iter()
                .map(|x| format!("m {} = {}", x.name, x.expression.trim())),
        );
    }
    out.extend(m.roles.iter().map(|x| format!("r {}", x.name)));
    out.push(format!("{} relationships", m.relationships.len()));
    out
}

/// Opens the copy again, compares it with what was meant and searches its bytes; returns the
/// bytes searched. `private` holds the redacted model and the source's report.
fn check(
    s: &Session,
    private: &Session,
    r: &Redactor,
    out: &Path,
    written: &[PathBuf],
) -> Result<u64, String> {
    let mut again = s.private();
    again
        .execute("file.open", &json!({"path": out}))
        .map_err(|e| format!("the redacted copy does not open again: {e}"))?;
    match (&private.model, &again.model) {
        (Some(meant), Some(m)) => {
            if outline(meant) != outline(m) {
                return Err("the redacted copy does not hold the same model".into());
            }
            verify_places(r, m)?;
        }
        (None, None) => {}
        _ => {
            return Err(format!(
                "the redacted copy's model does not read: {}",
                again.model_error.as_deref().unwrap_or("no model")
            ));
        }
    }
    match (&private.report, &again.report) {
        (Some(a), Some(b)) => {
            // the pictures are bytes, not strings: their number tells
            if a.resources.len() != b.resources.len() {
                return Err("the redacted copy does not hold the same report resources".into());
            }
            let (mut a, mut b) = (a.clone(), b.clone());
            a.resources.clear();
            b.resources.clear();
            let (a, b) = (
                serde_json::to_value(a).map_err(|e| e.to_string())?,
                serde_json::to_value(b).map_err(|e| e.to_string())?,
            );
            if !same_shape(&a, &b, 0) {
                return Err("the redacted copy does not hold the same report".into());
            }
        }
        (Some(_), None) => {
            return Err(format!(
                "the redacted copy's report does not read: {}",
                again.report_error.as_deref().unwrap_or("no report")
            ));
        }
        _ => {}
    }
    verify(r, written)
}

/// Searches every written byte for the collected values; returns the bytes scanned.
fn verify(r: &Redactor, written: &[PathBuf]) -> Result<u64, String> {
    let mut needles: Vec<(&str, Vec<u8>)> = Vec::new();
    for k in r.map.keys().filter(|k| k.len() >= MIN_SUBSTRING) {
        let json = escaped(k);
        for text in std::iter::once(k.as_str()).chain((json != *k).then_some(json.as_str())) {
            needles.push((k.as_str(), text.as_bytes().to_vec()));
            needles.push((
                k.as_str(),
                text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            ));
        }
    }
    let kinds: HashMap<&str, &str> = r.by_kind.iter().map(|(k, p)| (p.as_str(), *k)).collect();
    let kind_of = |k: &str| {
        r.map
            .get(k)
            .and_then(|p| kinds.get(p.as_str()))
            .copied()
            .unwrap_or("value")
    };
    let finders: Vec<(&str, &str, memchr::memmem::Finder<'_>)> = needles
        .iter()
        .map(|(k, n)| (*k, kind_of(k), memchr::memmem::Finder::new(n)))
        .collect();
    let mut scanned = 0u64;
    let mut scan = |what: &str, bytes: &[u8]| -> Result<(), String> {
        scanned = scanned.saturating_add(bytes.len() as u64);
        // a visual's code names public addresses and its author; a credential in it is another
        // matter
        let code = is_visual_code(what);
        for (_, kind, f) in &finders {
            if code && !matches!(*kind, "credential" | "connection") {
                continue;
            }
            if f.find(bytes).is_some() {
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
        let name = file_name(f);
        let label = if is_visual_code(&f.display().to_string()) {
            format!("CustomVisuals/{name}")
        } else {
            name.clone()
        };
        let is_pkg = matches!(ext(f).as_deref(), Some("pbix" | "pbit"));
        if !is_pkg {
            scan(&label, &bytes)?;
        }
        if name == "cache.abf"
            && let Ok((_, Some(abf))) =
                bicraft_pbix::read_data_model_keeping(&bytes, &bicraft_pbix::DataModelLimits::default())
        {
            scan("the decompressed .pbi/cache.abf", &abf)?;
        }
        if is_pkg {
            let pkg = bicraft_opc::Package::read_bytes(&bytes).map_err(|e| e.to_string())?;
            for part in &pkg.parts {
                scan(&format!("part {}", part.name), part.name.as_bytes())?;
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
                            && let Some(kind) = place_survivor(r, text.trim_start_matches('\u{feff}'), None)
                        {
                            return Err(format!(
                                "a redacted {kind} survives in the DataMashup part's queries"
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

/// Fails when a query of the reopened copy still holds, at a secret's place, a value replaced
/// at its places only.
fn verify_places(r: &Redactor, m: &SemanticModel) -> Result<(), String> {
    for (own, e) in m_texts(m) {
        if let Some(kind) = place_survivor(r, &e, own) {
            return Err(format!("a redacted {kind} survives in a query"));
        }
    }
    Ok(())
}

/// The kind of a value an M text still holds at a secret's place.
fn place_survivor(r: &Redactor, m: &str, own: Option<&str>) -> Option<&'static str> {
    let replaced = |v: &String| r.local.contains_key(v) || r.map.contains_key(v);
    let sql = crate::redact_m::sql_literals(m)
        .into_values()
        .flatten()
        .find(|n| replaced(&n.name));
    if let Some(n) = sql {
        return Some(n.kind);
    }
    secrets(m, own, &r.used)?
        .into_iter()
        .find(|s| replaced(&s.value))
        .map(|s| s.kind)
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
