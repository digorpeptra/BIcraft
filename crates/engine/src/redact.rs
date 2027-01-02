//! `file.redact` / `bicraft-cli redact` (ROADMAP M11.37): a copy of a PBIX, PBIT, PBIP or
//! model.bim that keeps what is known to be harmless, so a file can be shared in a bug report. The idea
//! comes from DashCraft's `redact.rs`; this is our own code.
//!
//! 1. **Collect.** The values that read as a secret, by their place or by what they look like: in the
//!    queries (`redact_m.rs`, `redact_wide.rs`), the model, the report, its bookmarks and its custom
//!    visuals' settings (`redact_find.rs`: URLs, paths, connection strings, accounts, keys).
//! 2. **Leave out** (`redact_strip.rs`), whatever they say: the queries, each replaced by a small one
//!    with the same columns and types, the comments, the descriptions, the notes of tools, the
//!    settings of the data sources, the texts of a `DataMashup`. No search is asked whether they hold a
//!    secret: a search knows the forms it was taught.
//! 3. **Replace** the values of 1 in what stays. The same value always gets the same placeholder
//!    (`server_1.redacted.invalid`, `credential_1`). A value that is short (under 4 characters), or
//!    that the name of a table, column, measure or query holds too, is replaced at its places only: the
//!    names are kept. With `data`, stored text values become `value_N`, with the literals that repeat
//!    them. The report's files are patched value by value (`redact_patch.rs`); the model's are written
//!    again, with the stored rows. `SecurityBindings` is left out.
//! 4. **Write and check.** The copy is opened again: it must hold the redacted model and a report
//!    of the same shape, and every byte of it (the decompressed `DataModel`, `cache.abf` and
//!    `DataMashup` too, UTF-8 and UTF-16LE) is searched for the replaced values. A survivor
//!    deletes the copy and fails.
//! 5. **Tell** (`redact_audit.rs`): the finished copy is read once more, and what it says that is not
//!    known to be harmless (`redact_known.rs`) is listed with its place. No answer says that a copy is
//!    clean, nor holds an original value. With `dry_run` the copy is made and read in a folder of its own
//!    under the temporary one, which goes with it: what is told is what the copy itself is told to hold.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use bicraft_data::m::shape::Shapes;
use bicraft_model::SemanticModel;
use bicraft_pbix::metadata_save::StoredModel;
use bicraft_pbix::structural::{Again, DataModelEditor, StructuralData};
use bicraft_vertipaq::CellValue;
use serde_json::{Map, Value, json};

use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::preview::store::StoredPart;
use crate::redact_audit::Audit;
use crate::redact_find::{
    Text, is_connection_string, is_format_word, is_placeholder, is_plain_word, is_strong_name, secrets_in,
};
use crate::redact_known::Known;
use crate::redact_m::{Secret, Used, classify, secrets, used_names};
use crate::redact_strip::{self as strip, Removed};
use crate::redact_wide::{Doubt, Flow, Found, Kind as Reads, Query, Seen, may_hold, search, search_formula};
use crate::write_memory::WriteMemory;
use crate::{Session, Source, redact_patch, redact_plain};

/// Shorter values are replaced at their places only, and not searched for in the written bytes
/// (they would match by chance).
const MIN_SUBSTRING: usize = 4;
/// Most distinct values collected (secrets) or data values replaced.
const MAX_VALUES: usize = 5_000_000;
/// Most files of a project read or checked.
const MAX_PROJECT_FILES: usize = 100_000;
/// Deepest JSON kept inside a JSON string that is opened.
const MAX_NESTED_JSON: usize = 12;
/// Deepest M evaluated from a text of another that is opened.
const MAX_NESTED_M: usize = 4;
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

/// Objects within one another that are read.
const MAX_DEPTH: usize = 200;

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
    /// The values of `map` in each spelling, with what replaces it and its placeholder (rebuilt before
    /// replacing).
    spelled: crate::redact_values::Values<(String, String)>,
    counters: HashMap<&'static str, usize>,
    by_kind: Vec<(&'static str, String)>,
    /// data values (whole strings only).
    data: HashMap<String, String>,
    /// The steps and parameters the data sources read their address from.
    used: Used,
    /// What the names of every query stand for (`redact_wide.rs`).
    flow: Flow,
    /// What the search could not settle, by place.
    unsettled: std::collections::BTreeSet<(&'static str, String)>,
    /// The names of the model's objects.
    names: std::collections::HashSet<String>,
    /// Whether one of them holds a credential, which other texts may then keep.
    named_credential: bool,
    /// Where each placeholder went, while a file is being rewritten.
    log: RefCell<BTreeMap<String, Places>>,
    /// The place being rewritten; empty: not logged.
    at: RefCell<String>,
    /// Whether the texts and the pictures of the report give way to plain ones (`redact_plain.rs`).
    plain: (bool, bool),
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
        let local = local || v.len() < MIN_SUBSTRING || is_format_word(v);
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

    /// Collects a literal at a secret's place, a common word too: that one is replaced there only.
    fn add_found(&mut self, f: &Found) {
        if !is_plain_word(&f.value) {
            self.add(&f.value, f.kind, f.local);
        } else if !self.local.contains_key(&f.value) && self.local.len() < MAX_VALUES {
            let ph = self.placeholder(&f.value, f.kind);
            self.local.insert(f.value.clone(), ph);
        }
    }

    /// Collects what a text that is no query holds at a secret's place; `own`: the name of the
    /// formula it is.
    fn collect_free(&mut self, s: &str, own: Option<&str>) {
        if own.is_some() || may_hold(s) {
            let seen = self.look(s, own);
            for f in &seen.found {
                self.add_found(f);
            }
            for v in &seen.joined {
                self.add(v, "credential", false);
            }
            for d in seen.doubts {
                self.unsettled
                    .insert((doubt_code(d), "a query kept in another text".into()));
            }
        }
    }

    /// Collects what the texts and the comments of a formula or a query read as, each by itself.
    fn collect_code(&mut self, s: &str) {
        for piece in crate::redact_wide::pieces(s) {
            for (v, kind) in secrets_in(&piece, Text::Plain) {
                self.add(&v, kind, false);
            }
        }
    }

    /// What a text that is not known for a query holds: read as one when it starts as one (a query kept in
    /// an annotation, in `UnappliedChanges`), its names followed too.
    fn look(&self, s: &str, own: Option<&str>) -> Seen {
        match s.split_whitespace().next() {
            Some("let" | "section" | "shared") => {
                let query = Query {
                    own: None,
                    table: None,
                    text: s,
                };
                search(s, None, Reads::M, &self.flow.with(&[query]))
            }
            _ => search_formula(s, own, &self.flow),
        }
    }

    /// Notes what the queries of a file make of their names; before any is collected.
    fn follow(&mut self, model: Option<&SemanticModel>, docs: &[String]) {
        let texts = model.map(m_texts).unwrap_or_default();
        let tables = model.map(table_queries).unwrap_or_default();
        let shared = texts.iter().filter(|(own, _)| own.is_some());
        let mut queries: Vec<Query<'_>> = shared
            .map(|(own, text)| Query {
                own: *own,
                table: None,
                text,
            })
            .collect();
        queries.extend(tables.iter().map(|(table, text)| Query {
            own: None,
            table: *table,
            text,
        }));
        queries.extend(docs.iter().map(|d| Query {
            own: None,
            table: None,
            text: d.trim_start_matches('\u{feff}'),
        }));
        self.flow = Flow::of(&queries);
        for d in self.flow.doubts() {
            self.unsettled.insert((doubt_code(d), "Power Query".into()));
        }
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
        self.named_credential = shared
            .iter()
            .filter_map(|k| self.map.get(k))
            .any(|p| p.starts_with("credential_"));
        for k in shared {
            if let Some(p) = self.map.remove(&k) {
                self.local.insert(k, p);
            }
        }
        let plain = self.map.iter().map(|(k, p)| (k.clone(), p.clone(), p));
        // the spellings of a value inside JSON text and inside an M or DAX literal
        let quoted = self.map.iter().flat_map(|(k, p)| {
            [
                (escaped(k), escaped(p), p),
                (k.replace('"', "\"\""), p.replace('"', "\"\""), p),
            ]
        });
        let all = plain
            .chain(quoted)
            .filter(|(k, _, _)| k.len() >= MIN_SUBSTRING)
            .map(|(k, new, p)| (k.into_bytes(), (new, p.clone())));
        self.spelled = crate::redact_values::Values::new(all);
    }

    /// What the copy of a file with the model `model` may say without a word of the answer.
    fn known(&self, model: Option<&SemanticModel>) -> Known {
        Known::of(model, self.by_kind.iter().map(|(_, p)| p.clone()))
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
        let mut out = String::new();
        let mut at = 0usize;
        while let Some((start, end, (new, p))) = self.spelled.next(s.as_bytes(), at) {
            out.push_str(s.get(at..start).unwrap_or_default());
            out.push_str(new);
            self.note(p, 1);
            at = end;
        }
        out.push_str(s.get(at..).unwrap_or_default());
        self.pairs(out)
    }

    /// `s` with the values replaced at their places only that it writes after a name (`password=abc`).
    fn pairs(&self, mut s: String) -> String {
        if self.local.is_empty() || !s.contains(['=', ':']) {
            return s;
        }
        let mut done = std::collections::HashSet::new();
        for (v, kind) in secrets_in(&s, Text::Plain) {
            if !done.insert(v.clone()) {
                continue;
            }
            let Some(p) = self
                .local
                .get(&v)
                .filter(|_| matches!(kind, "credential" | "server" | "database"))
            else {
                continue;
            };
            for before in [
                "=", ":", ": ", "=\"", "='", ": \"", ":\"", ": '", ":'", "= \"", "= '",
            ] {
                let old = format!("{before}{v}");
                let n = s.matches(&old).count();
                if n > 0 {
                    s = s.replace(&old, &format!("{before}{p}"));
                    self.note(p, n);
                }
            }
        }
        s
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

    /// `s`, no query, with the literals at a secret's place replaced, then every collected value.
    fn free(&self, s: &str, own: Option<&str>) -> String {
        if own.is_none() && !may_hold(s) {
            return self.text(s);
        }
        let seen = self.look(s, own);
        self.text(&splice(s, self.place_edits(&seen.found)).unwrap_or_else(|| s.to_string()))
    }

    /// The literals found at their places, with their placeholders.
    fn place_edits(&self, found: &[Found]) -> Vec<((usize, usize), String)> {
        let edit = |f: &Found| Some((f.span, m_text(self.whole(&f.value)?)));
        found.iter().filter_map(edit).collect()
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
                let own = formula_name(o);
                for (k, x) in o.iter_mut() {
                    if k == "$schema" {
                        continue;
                    }
                    let inner = kind_inside(doc, k, secret.then_some(""), named).is_some();
                    path.push(k.clone());
                    if let (Some(own), "expression", Value::String(s)) = (&own, k.as_str(), &mut *x) {
                        let at = match self.at.borrow().as_str() {
                            "" => String::new(),
                            base => format!("{base}: {}", path.join(".")),
                        };
                        *s = self.placed(&at, || self.free(s, Some(own)));
                    }
                    self.walk(doc, x, k, inner, path, nested);
                    path.pop();
                }
                // (a list kept by its addresses)
                if o.keys().any(|k| self.key(k).is_some()) {
                    *o = std::mem::take(o)
                        .into_iter()
                        .map(|(k, x)| (self.key(&k).unwrap_or(k), x))
                        .collect();
                }
            }
            _ => {}
        }
    }

    /// The new name of a property whose name reads as a secret.
    fn key(&self, k: &str) -> Option<String> {
        if !holds_address(k) || secrets_in(k, Text::Plain).is_empty() {
            return None;
        }
        Some(self.text(k)).filter(|new| new != k)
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
        // a report's text literal that holds JSON (the state of a custom visual)
        if doc == Doc::Report
            && nested < MAX_NESTED_JSON
            && let Some(inner) = literal(s).filter(|x| nested_json(x).is_some())
        {
            if let Some(p) = self.data_text(s, key) {
                return p;
            }
            let new = self.string(doc, &inner, key, secret, nested + 1);
            return if new == inner {
                s.to_string()
            } else {
                format!("'{}'", new.replace('\'', "''"))
            };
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
        // a formula of the report: the texts it compares with are stored values
        if doc == Doc::Report
            && key == "expression"
            && !self.data.is_empty()
            && let Some(new) = dax_text_literals(s, &mut |v| self.data.get(v).cloned())
        {
            return self.free(&new, None);
        }
        self.free(s, None)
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
        if depth > MAX_DEPTH {
            self.unsettled
                .insert((doubt_code(Doubt::TooDeep), "a text of JSON".into()));
            return;
        }
        match v {
            // (a password made of digits: which number it is would not be known in the copy)
            Value::Number(n) if kind == Some("credential") && n.as_u64().is_some_and(|n| n > 999) => {
                self.unsettled
                    .insert((doubt_code(Doubt::NotFollowed), format!("the number {key}")));
            }
            Value::String(s) => {
                if let Some(kind) = kind {
                    // a report's literal: its text; a number or a column is no credential
                    let text = literal(s);
                    let v = text.as_deref().unwrap_or(s);
                    let number = v.trim_end_matches(['L', 'D', 'M']);
                    if kind == "credential"
                        && text.is_none()
                        && key == "Value"
                        && number.len() > 3
                        && number.bytes().all(|b| b.is_ascii_digit())
                    {
                        self.unsettled
                            .insert((doubt_code(Doubt::NotFollowed), "a number of the report".into()));
                    }
                    if doc == Doc::Model || text.is_some() || key != "Value" {
                        let by_content = kind.is_empty() || is_connection_string(v);
                        self.add(v, if by_content { "" } else { kind }, false);
                    }
                    return;
                }
                let text = (doc == Doc::Report).then(|| literal(s)).flatten();
                if let Some(inner) = nested_json(text.as_deref().unwrap_or(s)) {
                    if nested >= MAX_NESTED_JSON {
                        self.unsettled
                            .insert((doubt_code(Doubt::TooDeep), "a text of JSON".into()));
                        return;
                    }
                    self.collect(doc, &inner, key, None, nested + 1, depth + 1);
                    return;
                }
                let how = if key.to_ascii_lowercase().ends_with("expression") {
                    Text::Code
                } else {
                    Text::Plain
                };
                self.collect_free(s, None);
                if how == Text::Code {
                    self.collect_code(s);
                }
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
                if let (Some(own), Some(s)) = (formula_name(o), o.get("expression").and_then(Value::as_str)) {
                    self.collect_free(s, Some(&own));
                }
                for (k, x) in o {
                    if k == "$schema" {
                        continue;
                    }
                    if holds_address(k) {
                        for (v, kind) in secrets_in(k, Text::Plain) {
                            self.add(&v, kind, false);
                        }
                    }
                    let inner = kind_inside(doc, k, kind, named);
                    self.collect(doc, x, k, inner, nested, depth + 1);
                }
            }
            _ => {}
        }
    }

    /// Collects a query's secrets by their place, then by content its comments and texts. `at` names
    /// it for what cannot be settled; `nested`: how many queries evaluate this one.
    fn collect_m(&mut self, expr: &str, own: Option<&str>, at: &str, nested: usize) {
        for s in secrets(expr, own, &self.used).unwrap_or_default() {
            self.add(&s.value, s.kind, s.local);
        }
        let limits = bicraft_data::Limits::default();
        if !reads_as_m(expr, &limits) {
            self.unsettled.insert(("query_unread", at.into()));
        }
        let seen = search(expr, own, Reads::M, &self.flow);
        for d in &seen.doubts {
            self.unsettled.insert((doubt_code(*d), at.into()));
        }
        for f in &seen.found {
            self.add_found(f);
        }
        for v in &seen.joined {
            self.add(v, "credential", false);
        }
        for (v, span) in &seen.texts {
            for (v, kind) in secrets_in(v, Text::Plain) {
                self.add(&v, kind, false);
            }
            if seen.evaluated.contains(span) {
                if nested < MAX_NESTED_M {
                    self.collect_m(v, None, at, nested + 1);
                } else {
                    self.unsettled.insert((doubt_code(Doubt::TooDeep), at.into()));
                }
            }
        }
        for (v, kind) in secrets_in(expr, Text::Code) {
            self.add(&v, kind, false);
        }
        for n in self.sql_names(expr, own).into_values().flatten() {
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

    /// The names the native SQL of a query reads from, by literal.
    fn sql_names(
        &self,
        expr: &str,
        own: Option<&str>,
    ) -> BTreeMap<(usize, usize), Vec<crate::redact_sql::SqlName>> {
        let named: Vec<&str> = self.flow.native().collect();
        crate::redact_m::sql_literals(expr, own, &named)
    }

    /// `expr` with its secrets replaced: the literals at their places, then every value.
    fn m(&self, expr: &str, own: Option<&str>) -> String {
        self.m_within(expr, own, 0)
    }

    fn m_within(&self, expr: &str, own: Option<&str>, nested: usize) -> String {
        let by_place: HashMap<(usize, usize), Secret> = secrets(expr, own, &self.used)
            .unwrap_or_default()
            .into_iter()
            .map(|s| (s.span, s))
            .collect();
        let seen = search(expr, own, Reads::M, &self.flow);
        let wide: HashMap<(usize, usize), &Found> = seen.found.iter().map(|f| (f.span, f)).collect();
        let sql = self.sql_names(expr, own);
        let mut edits = Vec::new();
        for (value, span) in &seen.texts {
            let place = by_place.get(span).map(|s| &s.value);
            let place = place.or_else(|| wide.get(span).map(|f| &f.value));
            let new = match place.and_then(|v| self.whole(v)) {
                Some(p) => p.clone(),
                None if seen.evaluated.contains(span) && nested < MAX_NESTED_M => {
                    self.m_within(value, None, nested + 1)
                }
                None => match sql.get(span) {
                    Some(names) => self.text(&self.sql(value, names)),
                    None => self.text(value),
                },
            };
            if new != *value {
                edits.push((*span, bicraft_data::m::sources::text_literal(&new)));
            }
        }
        edits.sort_by_key(|(span, _)| *span);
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
            let at = own.map_or_else(|| "a table's query".to_string(), |n| format!("query {n}"));
            self.collect_m(e, *own, &at, 0);
        }
        if let Ok(v) = serde_json::to_value(m) {
            self.collect(Doc::Model, &v, "", None, 0, 0);
        }
    }
}

/// The queries of the model's tables, each with its table's name, and those of their refresh policies.
fn table_queries(m: &SemanticModel) -> Vec<(Option<&str>, std::borrow::Cow<'_, str>)> {
    let mut out = Vec::new();
    for t in &m.tables {
        let queries = t
            .partitions
            .iter()
            .filter(|p| crate::mquery::is_m(&p.source_type))
            .filter_map(|p| p.expression.as_deref());
        out.extend(queries.map(|e| (Some(t.name.as_str()), e.into())));
        let policy = crate::refresh_policy::own_texts(t);
        out.extend(policy.into_iter().map(|(_, text)| (None, text.into())));
    }
    out
}

/// Whether the name of a property may hold an address, an account or a path.
fn holds_address(k: &str) -> bool {
    k.contains(['@', '/', '\\', '='])
}

/// The name of a formula that says it holds a credential (a measure `ApiKey`).
fn formula_name(o: &Map<String, Value>) -> Option<String> {
    let name = o.get("name").and_then(Value::as_str)?;
    is_strong_name(name).then(|| name.to_string())
}

/// Whether an M text, an expression or a section document, is written as the language asks.
fn reads_as_m(text: &str, limits: &bicraft_data::Limits) -> bool {
    use bicraft_data::m::scan::{is_section, section_members};
    let expressions = if is_section(text, limits) {
        match section_members(text, limits) {
            Ok((_, members)) => members.into_iter().map(|m| m.expression).collect(),
            Err(_) => return false,
        }
    } else {
        vec![text.to_string()]
    };
    bicraft_data::m::analyze_all(expressions, limits)
        .iter()
        .all(|a| a.syntax.is_none())
}

/// How a doubt is named in the answer.
fn doubt_code(d: Doubt) -> &'static str {
    match d {
        Doubt::NotFollowed => "credential_not_followed",
        Doubt::AddressInRows => "address_in_rows",
        Doubt::EvaluatedText => "evaluated_text",
        Doubt::TooDeep => "too_deep",
        Doubt::KeyLike => "key_like",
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
pub(crate) fn model_names(m: &SemanticModel) -> std::collections::HashSet<String> {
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
    if named
        && ["value", "val", "defaultValue"]
            .iter()
            .any(|v| k.eq_ignore_ascii_case(v))
    {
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
    let says = |k: &str| {
        [
            "name",
            "key",
            "propertyname",
            "setting",
            "parameter",
            "property",
            "field",
        ]
        .iter()
        .any(|n| k.eq_ignore_ascii_case(n))
    };
    o.iter()
        .any(|(k, v)| says(k) && v.as_str().is_some_and(is_strong_name))
}

/// The text of a report's text literal (`'it''s'`).
pub(crate) fn literal(s: &str) -> Option<String> {
    let inner = s.strip_prefix('\'')?.strip_suffix('\'')?;
    Some(inner.replace("''", "'"))
}

/// JSON kept inside a string: an object or an array.
pub(crate) fn nested_json(s: &str) -> Option<Value> {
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
pub(crate) fn keeps_type(s: &str) -> bool {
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
    for p in m.roles.iter_mut().flat_map(|x| &mut x.table_permissions) {
        if let Some(e) = &mut p.filter_expression
            && let Some(new) = dax_text_literals(e, &mut |v| (!keeps_type(v)).then(|| r.data_value(v)))
        {
            *e = new;
        }
    }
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

/// With `data`: the texts of the formulas a model keeps beside its measures and columns (the items of a
/// calculation group, a KPI's) get the placeholders of the stored
/// values.
fn redact_formula_data(r: &mut Redactor, v: &mut Value, inside: bool, depth: usize) {
    if depth > 200 {
        return;
    }
    match v {
        Value::Array(a) => {
            for x in a {
                redact_formula_data(r, x, inside, depth + 1);
            }
        }
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                let formula = matches!(
                    k.as_str(),
                    "statusExpression" | "targetExpression" | "trendExpression"
                ) || inside && k == "expression";
                if let (true, Value::Array(lines)) = (formula, &*x) {
                    let lines: Vec<&str> = lines.iter().filter_map(Value::as_str).collect();
                    *x = json!(lines.join("\n"));
                }
                if let (true, Value::String(s)) = (formula, &mut *x) {
                    let new = dax_text_literals(s, &mut |v| (!keeps_type(v)).then(|| r.data_value(v)));
                    if let Some(new) = new {
                        *s = new;
                    }
                    continue;
                }
                let inside = inside || matches!(k.as_str(), "calculationItems" | "detailRowsDefinition");
                redact_formula_data(r, x, inside, depth + 1);
            }
        }
        _ => {}
    }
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

/// The length of the permission bindings of a `DataMashup`.
fn bindings_len(bytes: &[u8]) -> Result<usize, String> {
    let read = bicraft_pbix::mashup::DataMashup::read(bytes);
    read.map(|m| m.bindings.len()).map_err(|e| e.to_string())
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
        r.collect_m(d.trim_start_matches('\u{feff}'), None, "DataMashup", 0);
    }
    walk_mashup(bytes, &mut |name, data| {
        if !is_m_part(name) {
            collect_part(r, Doc::Model, name, data);
        }
        Ok(None)
    })?;
    Ok(())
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
pub(crate) fn is_visual_code(name: &str) -> bool {
    name.replace('\\', "/")
        .to_ascii_lowercase()
        .split('/')
        .any(|p| p == "customvisuals")
}

/// Parts that name other parts: nothing in them is the author's.
pub(crate) fn is_packaging(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l == "[content_types].xml" || l.ends_with("/[content_types].xml") || l.ends_with(".rels")
}

/// The text of a part or file that holds text.
pub(crate) fn text_part(name: &str, bytes: &[u8]) -> Option<(String, bicraft_opc::Encoding)> {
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
    note_name(r, name);
    let Some((text, _)) = text_part(name, bytes) else {
        if is_picture(name) {
            note_picture(r, name, bytes);
        } else {
            let known = text_part(name, b" ").is_some();
            let code = if known { "part_unread" } else { "part_unknown" };
            r.unsettled.insert((code, name.to_string()));
        }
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
    if is_json(name) {
        r.unsettled.insert(("part_unread", name.to_string()));
    }
    if how == Text::Plain {
        r.collect_free(&text, None);
    }
    for (v, kind) in secrets_in(&text, how) {
        r.add(&v, kind, false);
    }
}

/// Notes a part or file whose own name reads as an account or a credential: names are kept.
fn note_name(r: &mut Redactor, name: &str) {
    let said = |p: &str| {
        let all = secrets_in(p, Text::Plain);
        all.iter()
            .any(|(_, kind)| matches!(*kind, "account" | "credential"))
    };
    // (`ana@corp.example.bookmark.json`)
    let without = |p: &str| {
        let mut stem = p;
        (0..3).any(|_| {
            stem = stem.rsplit_once('.').map_or("", |(s, _)| s);
            said(stem)
        })
    };
    if name.split(['/', '\\']).any(|p| said(p) || without(p)) {
        r.unsettled.insert(("in_a_name", name.to_string()));
    }
}

/// Shortest text looked for in a picture's bytes: shorter ones come by chance.
const MIN_PICTURE_TEXT: usize = 12;

/// Notes a picture that keeps an account or a credential in the texts beside its image (its author, its
/// comment). Pictures are copied as they are.
fn note_picture(r: &mut Redactor, name: &str, bytes: &[u8]) {
    // (a font names its maker)
    if is_font(name) {
        return;
    }
    let texts = bytes.split(|b| !matches!(b, b' '..=b'~'));
    let mut texts = texts
        .filter(|t| t.len() >= MIN_PICTURE_TEXT && t.iter().any(|b| matches!(b, b'@' | b'=' | b':' | b'<')))
        .filter_map(|t| std::str::from_utf8(t).ok());
    if texts.any(|t| {
        let all = secrets_in(t, Text::Xml);
        all.iter()
            .any(|(_, kind)| matches!(*kind, "account" | "credential" | "connection"))
    }) {
        r.unsettled.insert(("picture_text", name.to_string()));
    }
}

/// Whether a part's name says it holds JSON.
fn is_json(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [".json", ".pbir", ".pbism", ".pbip", ".platform", ".bim"]
        .iter()
        .any(|e| l.ends_with(e))
}

/// Whether a part's name says it holds a font.
pub(crate) fn is_font(name: &str) -> bool {
    ext(Path::new(name)).is_some_and(|e| ["woff", "woff2", "ttf", "otf"].contains(&e.as_str()))
}

/// Whether a part's name says it holds a picture or a font.
pub(crate) fn is_picture(name: &str) -> bool {
    ext(Path::new(name)).is_some_and(|e| {
        [
            "png", "jpg", "jpeg", "gif", "bmp", "webp", "ico", "tif", "tiff", "woff", "woff2", "ttf", "otf",
        ]
        .contains(&e.as_str())
    })
}

/// A text part with its values replaced and every other byte kept; `None` when nothing changes
/// (or it holds no text).
fn redact_part(
    r: &Redactor,
    known: &Known,
    removed: &mut Removed,
    doc: Doc,
    name: &str,
    bytes: &[u8],
) -> Option<Vec<u8>> {
    if is_visual_code(name) || is_packaging(name) {
        return None;
    }
    if let Some(new) = plain_picture(r, name, bytes, removed) {
        return Some(new);
    }
    let (text, enc) = text_part(name, bytes)?;
    let new = redacted_document(r, known, removed, doc, name, &text);
    (new != text).then(|| bicraft_opc::encode_text(&new, enc))
}

/// The plain picture in the place of `name`, when the copy is asked for these.
fn plain_picture(r: &Redactor, name: &str, bytes: &[u8], removed: &mut Removed) -> Option<Vec<u8>> {
    let new = r.plain.1.then(|| redact_plain::picture(name, bytes)).flatten()?;
    strip::count(removed, "pictures");
    Some(new)
}

/// The text of a part or file of the report as the copy has it. What gives way whole goes first: no
/// placeholder is said to be where it is not.
fn redacted_document(
    r: &Redactor,
    known: &Known,
    removed: &mut Removed,
    doc: Doc,
    name: &str,
    text: &str,
) -> String {
    let plain = (r.plain != (false, false))
        .then(|| redact_plain::document(text, known, r.plain, removed))
        .flatten();
    let new = redact_text(r, doc, plain.as_deref().unwrap_or(text));
    stripped(name, new, known, removed)
}

/// What is known to be harmless in the texts of the documents of a report: what `known` is, and the names
/// that they refer to one another by.
fn known_in_report<'a>(
    r: &Redactor,
    known: &Known,
    texts: impl Iterator<Item = std::borrow::Cow<'a, str>>,
) -> Known {
    let mut known = known.clone();
    if r.plain.0 {
        for v in texts.filter_map(|t| nested_json(&t)) {
            redact_plain::references(&v, &mut known, 0);
        }
    }
    known
}

/// A part or file of the report without what no reader of the copy needs.
fn stripped(name: &str, text: String, known: &Known, removed: &mut Removed) -> String {
    if let Some(old) = nested_json(&text) {
        let mut new = old.clone();
        strip::document(&mut new, known, removed, 0);
        if new == old {
            return text;
        }
        return redact_patch::json(&text, &old, &new).unwrap_or_else(|| new.to_string());
    }
    if name.to_ascii_lowercase().ends_with(".dax")
        && let Some(new) = strip::formula(&text)
    {
        let n = removed.entry("comments").or_insert(0);
        *n = n.saturating_add(1);
        return new;
    }
    text
}

fn redact_text(r: &Redactor, doc: Doc, text: &str) -> String {
    let Some(old) = nested_json(text) else {
        return if text.trim_start_matches('\u{feff}').trim_start().starts_with('<') {
            r.text(text)
        } else {
            r.free(text, None)
        };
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
    if data {
        redact_formula_data(r, &mut v, false, 0);
    }
    r.placed(base, || r.walk(Doc::Model, &mut v, "", false, &mut Vec::new(), 0));
    serde_json::from_value(v).map_err(|e| format!("internal: the redacted model does not read back: {e}"))
}

/// The model of a copy: without its queries, its comments and what tools noted ([`strip`]), then with the
/// values found replaced. `stored`: the tables whose rows the file keeps by itself.
fn copied_model(
    r: &mut Redactor,
    known: &Known,
    model: &SemanticModel,
    data: bool,
    stored: &dyn Fn(&str) -> bool,
    removed: &mut Removed,
) -> Result<SemanticModel, String> {
    let mut m = model.clone();
    strip::queries(&mut m, stored, removed);
    let m = redact_whole_model(r, &m, data, "model")?;
    let mut v = serde_json::to_value(&m).map_err(|e| e.to_string())?;
    strip::model(&mut v, known, removed);
    serde_json::from_value(v).map_err(|e| format!("internal: the redacted model does not read back: {e}"))
}

/// What stands for a query that does not read as Power Query.
const NO_SHAPE: &str = "// left out: this text does not read as Power Query";

/// The model that `model.document {m_source: "redact"}` documents: of each query its shape alone
/// ([`Shapes`]), whatever its texts, numbers and names say, and elsewhere the values found replaced.
pub(crate) fn redact_model(model: &SemanticModel) -> Result<SemanticModel, String> {
    let mut r = Redactor::default();
    r.follow(Some(model), &[]);
    r.collect_model(model);
    r.freeze(Some(model));
    let mut m = redact_whole_model(&mut r, model, false, "")?;
    let known = r.known(Some(model));
    let own = |s: &str| known.is_name(s) || known.is_issued(s);
    let limits = bicraft_data::Limits::default();
    let mut shapes = Shapes::default();
    rewrite_m(&mut m, &mut |text| {
        Ok(Some(
            shapes.of(text, &own, &limits).unwrap_or_else(|| NO_SHAPE.into()),
        ))
    })?;
    // (the older form of a table's query: a text for its source, in its language)
    for p in m.tables.iter_mut().flat_map(|t| &mut t.partitions) {
        if p.source_type.eq_ignore_ascii_case("query") {
            p.expression = None;
        }
    }
    Ok(m)
}

/// One file of a project.
struct ProjectFile {
    from: PathBuf,
    /// Relative to the project's folder, with `/`.
    rel: String,
    /// Its text, when it holds text.
    text: Option<(String, bicraft_opc::Encoding)>,
}

/// `path` relative to `root`, with `/`.
fn relative(root: &Path, path: &Path) -> Result<String, String> {
    Ok(path
        .strip_prefix(root)
        .map_err(|_| format!("{}: outside the project's folder", path.display()))?
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/"))
}

/// Whether a file is one of a project whose model is in the form `format`: a copy, a backup or the
/// model in its other form, which nothing reads, may be an older version.
fn is_project_file(rel: &str, format: bicraft_pbip::ModelFormat) -> bool {
    let l = rel.to_ascii_lowercase();
    let Some((top, rest)) = l.split_once('/') else {
        return true;
    };
    if top.ends_with(".semanticmodel") {
        let tmdl = format == bicraft_pbip::ModelFormat::Tmdl;
        if l.ends_with(".bim") {
            return !tmdl && rest == "model.bim";
        }
        if rest.starts_with("definition/") {
            return tmdl && rest.ends_with(".tmdl");
        }
        // (a script tab: queries that nothing in the project reads)
        if rest.ends_with(".tmdl") {
            return false;
        }
    }
    let resource = rest.starts_with("staticresources/") || is_visual_code(rest);
    resource || text_part(rel, b" ").is_some()
}

/// The files of a project to copy: its `.pbip` and its two folders without their `.pbi` folders
/// (the machine's settings and the data cache). What is no file of a project is left out and named in
/// `done`. `Err`: a file that does not read.
fn project_files(
    root: &Path,
    pbip: &Path,
    folders: &[&Path],
    format: bicraft_pbip::ModelFormat,
    done: &mut Outcome,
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
                // (a hidden folder is a tool's own)
                if !e.file_name().to_string_lossy().starts_with('.') {
                    stack.push((e.path(), depth + 1));
                } else if !e.file_name().eq_ignore_ascii_case(".pbi") {
                    done.removed.push(relative(root, &e.path())?);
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
        done.notes
            .push(format!("{links} links to other files or folders were not copied"));
    }
    paths.sort();
    let mut out = Vec::with_capacity(paths.len());
    for from in paths {
        let rel = relative(root, &from)?;
        if !is_project_file(&rel, format) {
            done.removed.push(rel);
            continue;
        }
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
    // (gone again when nothing comes to be in it)
    let made = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .map(|dir| bicraft_env::files::create_dirs(dir).map_err(|e| format!("{}: {e}", dir.display())));
    let _made = made.transpose()?;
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
    /// What the copy leaves out, whatever it said.
    left_out: Removed,
    /// What it keeps because it is harmless or has to be there: a code ([`KEPT`]) and where.
    kept: std::collections::BTreeSet<(&'static str, String)>,
    notes: Vec<String>,
    data_values: usize,
    /// What could not be checked: a code ([`UNCHECKED`]) and where.
    unchecked: std::collections::BTreeSet<(&'static str, String)>,
    /// What the stored rows take while they are cleaned and searched ([`Outcome::room`]).
    memory: bicraft_mem::Reservation,
    /// Where it is counted; `None`: the process'.
    pool: Option<&'static bicraft_mem::Pool>,
}

impl Outcome {
    /// Reserves what cleaning, then searching a copy of the `DataModel` `part` takes: the copy before and after, and what is read of
    /// its backup at once; all of it, beside the one written, for a part that is not read by ranges.
    fn room(&mut self, part: &bicraft_opc::Part) -> Result<(), String> {
        let size = usize::try_from(part.len()).unwrap_or(usize::MAX);
        let mut take = |all: usize| {
            let more = all.saturating_sub(self.memory.bytes());
            self.memory.grow(more, None, &mut |_| 0).map_err(|e| {
                format!(
                    "the copy of its stored rows needs about {} of memory, {e}",
                    bicraft_mem::size_text(all)
                )
            })
        };
        take(size.saturating_mul(2))?;
        let bytes = part.bytes().map_err(|e| e.to_string())?;
        let backup = bicraft_pbix::structural::backup_size(&bytes).map_err(|e| e.to_string())?;
        let source = &&*bytes;
        let stored = StoredModel::open(source, &bicraft_pbix::DataModelLimits::default());
        // (the texts of a column are read from all of its dictionary, beside it)
        let dictionaries = stored.iter().flat_map(|stored| stored.files());
        let dictionaries = dictionaries.filter(|f| f.kind == bicraft_abf::FileKind::Dictionary);
        let largest = dictionaries.map(|f| f.size).max().unwrap_or(0);
        let read = usize::try_from(backup).unwrap_or(usize::MAX).saturating_mul(2);
        take(size.saturating_mul(2).saturating_add(match stored.is_ok() {
            true => read.min(READ_AT_ONCE.saturating_add(largest.saturating_mul(2))),
            false => read,
        }))
    }
}

/// The bytes of a stored backup held at once while it is read by ranges: a piece of it searched, and the blocks that others read.
const READ_AT_ONCE: usize = if cfg!(test) { 1 << 20 } else { 128 << 20 };

/// What a copy may hold that could not be checked: its code in the answer, and its words. In the order of the
/// answer: what is most likely to tell something first.
const UNCHECKED: &[(&str, &str)] = &[
    (
        "in_a_name",
        "an address, an account or a credential is also part of a name, and names are kept",
    ),
    (
        "rows",
        "the stored rows of the table are kept: run with data to replace their texts",
    ),
    ("data_kept", "the text values of a table could not be replaced"),
    (
        "old_rows",
        "the stored data may keep values that no row has any more",
    ),
    ("data_unread", "the stored data could not be searched"),
    (
        "numbers",
        "the numbers, dates and logical values of the table's rows are kept",
    ),
    ("query_kept", "a query is not the small one that takes its place"),
    (
        "formula_text",
        "a formula holds a text or a number that is no name of the model: it is kept, and nobody checked it",
    ),
    (
        "report_text",
        "a text of the report is kept, and nobody checked it: a text box, a title, a filter, a setting",
    ),
    (
        "picture_text",
        "a picture keeps an account or a credential in the texts beside its image, and pictures are kept",
    ),
    ("picture", "a picture is kept as it is: it may show anything"),
    ("file_text", "the text of a file is kept, and nobody checked it"),
    ("format_text", "a number format holds a text, which is kept"),
    ("property", "a property holds a text BIcraft does not know"),
    ("too_deep", "a text is nested too deep to be read"),
    ("part_unknown", "a part BIcraft does not know was copied as it is"),
    ("part_unread", "a part does not read as what its name says"),
    (
        "old_files",
        "the stored data holds a file that belongs to no table of the model: it was kept",
    ),
    (
        "backup_text",
        "a document of the stored data holds a text BIcraft does not know",
    ),
    (
        "metadata_record",
        "a record of the model's metadata that BIcraft does not know was kept",
    ),
    ("font", "a font is kept as it is"),
    (
        "visual_code",
        "the code and the files of a custom visual are kept as they are",
    ),
];
/// What a copy keeps because it is known to be harmless, or because the file needs it: its code in the
/// answer, and its words.
const KEPT: &[(&str, &str)] = &[
    (
        "names",
        "names are kept as they are, those that formulas give to variables and columns too: read them",
    ),
    (
        "words",
        "the words of the file formats, colours, number formats, identifiers, numbers of four digits at most and texts of two characters are kept and not listed",
    ),
];
/// Most of them listed one by one.
const MAX_UNCHECKED: usize = 100_000;

pub(crate) fn file_redact(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["path", "out", "data", "texts", "pictures", "overwrite", "dry_run"],
    )?;
    let path = str_param(p, "path")?.to_string();
    let data = opt_bool(p, "data")?.unwrap_or(false);
    let texts = opt_bool(p, "texts")?.unwrap_or(false);
    let pictures = opt_bool(p, "pictures")?.unwrap_or(false);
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
    let opened = private.execute("file.open", &json!({"path": path}))?;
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
    // a dry run makes the copy where nobody looks: only the copy says what it keeps
    let aside = dry_run
        .then(|| bicraft_env::scratch::Scratch::new("redact-dry"))
        .transpose()
        .map_err(|e| format!("cannot create a temporary folder: {e}"))?;
    let pout = match (&aside, s.server_config()) {
        (Some(aside), _) => aside.join(dry_name(&pin, &pout, kind)),
        (None, Some(server)) => server.resolve(&out).map_err(|e| e.to_string())?,
        (None, None) => pout,
    };
    // (an error never names that folder)
    let said = |e: String| match &aside {
        Some(aside) => e.replace(&format!("{}{}", aside.display(), std::path::MAIN_SEPARATOR), ""),
        None => e,
    };
    let mut r = Redactor {
        plain: (texts, pictures),
        ..Redactor::default()
    };
    let pool = s.preview.memory_pool();
    let mut done = Outcome {
        memory: pool.empty(bicraft_mem::Class::Io),
        pool: Some(pool),
        ..Outcome::default()
    };
    done.notes.extend(crate::disk::interrupted_in(&opened));
    let written = match kind {
        Kind::Package => redact_package(&mut private, &mut r, &pout, data, &mut done),
        Kind::Project => redact_project(&mut private, &mut r, &pin, &pout, data, &mut done),
        Kind::Bim => redact_bim(&mut private, &mut r, &pin, &pout, data, &mut done),
    }
    .map_err(said)?;
    // (a server's session opens the copy by its path from the root; one made aside is under no root)
    let (opens, at) = match &aside {
        Some(_) => (Session::default(), pout.display().to_string()),
        None => (s.private(), out.clone()),
    };
    let scanned = match check(&opens, &private, &r, &at, &written, data, &mut done) {
        Ok(n) => n,
        Err(e) => {
            for f in &written {
                let _ = if f.is_dir() {
                    std::fs::remove_dir_all(f)
                } else {
                    std::fs::remove_file(f)
                };
            }
            return Err(said(format!("{e}; the copy was deleted")));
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
    if data {
        done.notes.push(DATA_PROMISE.into());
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
        "texts": texts,
        "pictures": pictures,
        "removed_parts": done.removed,
        "notes": done.notes,
    });
    if let Some(o) = result.as_object_mut() {
        strip::parts(&mut done.left_out, done.removed.len());
        let words = |all: &[(&str, &'static str)], code: &str| {
            all.iter().find(|(c, _)| *c == code).map_or("", |(_, w)| *w)
        };
        let left_out: Vec<Value> = done
            .left_out
            .iter()
            .map(|(code, n)| json!({"code": code, "count": n, "what": words(strip::REMOVED, code)}))
            .collect();
        o.insert("left_out".into(), json!(left_out));
        let listed = |all: &std::collections::BTreeSet<(&'static str, String)>,
                      w: &[(&str, &'static str)]| {
            let mut all: Vec<_> = all.iter().collect();
            // (each kind stays in the order of its places)
            all.sort_by_key(|(code, _)| w.iter().position(|(c, _)| c == code));
            all.into_iter()
                .take(MAX_UNCHECKED)
                .map(|(code, at)| {
                    json!({"code": code, "place": r.placed("", || r.text(at)), "what": words(w, code)})
                })
                .collect::<Vec<Value>>()
        };
        let summary: Vec<Value> = UNCHECKED
            .iter()
            .filter_map(|(code, what)| {
                let n = done.unchecked.iter().filter(|(c, _)| c == code).count();
                (n > 0).then(|| json!({"code": code, "count": n, "what": what}))
            })
            .collect();
        // never anything else: no reading of a copy proves that it holds no secret
        o.insert("verified".into(), json!(false));
        o.insert(
            "check".into(),
            json!({
                "summary": summary,
                "bytes_searched": scanned,
                "kept": listed(&done.kept, KEPT),
                "kept_count": done.kept.len(),
                "unchecked": listed(&done.unchecked, UNCHECKED),
                "unchecked_count": done.unchecked.len(),
            }),
        );
    }
    Ok(result)
}

/// The name of the copy a dry run makes: that of `out`, else of the file itself.
fn dry_name(path: &Path, out: &Path, kind: Kind) -> PathBuf {
    let of = if out.file_name().is_some() { out } else { path };
    let ext = match kind {
        Kind::Project => "pbip".into(),
        _ => ext(path).unwrap_or_default(),
    };
    let stem = of.file_stem().and_then(|n| n.to_str()).unwrap_or("copy");
    PathBuf::from(format!("{stem}.{ext}"))
}

/// What `data` replaces and what it does not.
const DATA_PROMISE: &str = "with data, the text values of the stored rows, of literal tables and of formulas were replaced; numbers, dates, times, logical and binary values were kept, as were names and, unless texts and pictures are asked for, titles and pictures";

/// Collects the values of a package's queries, model and parts.
fn collect_package(
    r: &mut Redactor,
    model: Option<&SemanticModel>,
    package: &bicraft_opc::Package,
) -> Result<(), String> {
    let mashup =
        |e: String| format!("the DataMashup part cannot be read ({e}), so its queries cannot be redacted");
    let mut docs = Vec::new();
    for part in package
        .parts
        .iter()
        .filter(|p| is_mashup(&p.name) && !p.is_deferred())
    {
        docs.extend(mashup_m_documents(&part.data).map_err(mashup)?);
    }
    r.follow(model, &docs);
    if let Some(m) = model {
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
            r.unsettled.insert(("part_unknown", part.name.clone()));
        } else if is_mashup(&part.name) {
            collect_mashup(r, &part.data).map_err(mashup)?;
        } else if !part.name.eq_ignore_ascii_case(bicraft_pbix::DATA_MODEL_SCHEMA) {
            collect_part(r, doc_of(&part.name), &part.name, &part.data);
        }
    }
    Ok(())
}

/// The part of the queries that were edited and not applied yet.
const UNAPPLIED: &str = "UnappliedChanges";

/// Whether a file of a project holds the model's own text.
pub(crate) fn is_model_text(rel: &str) -> bool {
    let l = rel.to_ascii_lowercase();
    l.ends_with(".tmdl") || l.ends_with("/model.bim")
}

/// Collects the properties and annotations of a TMDL script, which no model holds.
fn collect_script(r: &mut Redactor, text: &str) {
    for line in text.lines().map(str::trim) {
        let annotation = ["annotation ", "extendedProperty "]
            .iter()
            .find_map(|k| line.strip_prefix(k))
            .and_then(|l| l.split_once('='))
            .filter(|(name, _)| is_strong_name(name))
            .map(|(_, v)| (v, "credential"));
        let value = annotation.or_else(|| {
            let (key, v) = line.split_once(':')?;
            Some((v, property(Doc::Model, key)?))
        });
        if let Some((v, kind)) = value {
            let v = v.trim();
            let v = v.strip_prefix('"').and_then(|x| x.strip_suffix('"')).unwrap_or(v);
            r.add(
                &v.replace("\"\"", "\""),
                if is_connection_string(v) { "" } else { kind },
                false,
            );
        }
    }
}

/// Collects the values of a project's model and files.
fn collect_project(r: &mut Redactor, model: &SemanticModel, files: &[ProjectFile]) {
    r.follow(Some(model), &[]);
    r.collect_model(model);
    for f in files {
        if !is_visual_code(&f.rel) {
            note_name(r, &f.rel);
        }
        let Some((text, _)) = &f.text else {
            if is_picture(&f.rel) {
                match std::fs::read(&f.from) {
                    Ok(bytes) => note_picture(r, &f.rel, &bytes),
                    Err(_) => {
                        r.unsettled.insert(("part_unread", f.rel.clone()));
                    }
                }
            } else if !is_visual_code(&f.rel) {
                let known = text_part(&f.rel, b" ").is_some();
                let code = if known { "part_unread" } else { "part_unknown" };
                r.unsettled.insert((code, f.rel.clone()));
            }
            continue;
        };
        if is_visual_code(&f.rel) {
            continue;
        }
        if f.rel.to_ascii_lowercase().ends_with(".tmdl") {
            // what the model does not carry: the comments, and the scripts beside it
            for (v, kind) in secrets_in(text, Text::Code) {
                r.add(&v, kind, false);
            }
            r.collect_free(text, None);
            r.collect_code(text);
            if !f.rel.contains("/definition/") {
                collect_script(r, text);
            }
        } else if !is_model_text(&f.rel) {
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
}

fn redact_package(
    private: &mut Session,
    r: &mut Redactor,
    out: &Path,
    data: bool,
    done: &mut Outcome,
) -> Result<Vec<PathBuf>, String> {
    let model = private.model.clone();
    let Some(Source::Package { package, .. }) = private.source.as_mut() else {
        return Err("internal: the package went away".into());
    };
    collect_package(r, model.as_ref(), package)?;
    r.freeze(model.as_ref());
    let known = r.known(model.as_ref());
    // (a PBIX keeps its rows in the DataModel; a PBIT has those its queries write)
    let has_rows = package.get(bicraft_pbix::DATA_MODEL).is_some();

    // the model first: the report's literals of data values need them all
    let new_model = match &model {
        Some(m) => Some(copied_model(
            r,
            &known,
            m,
            data,
            &|_| has_rows,
            &mut done.left_out,
        )?),
        None => None,
    };
    if let (Some(old), Some(new)) = (&model, &new_model) {
        if let Some(part) = package.get(bicraft_pbix::DATA_MODEL_SCHEMA) {
            let (name, stored) = (part.name.clone(), part.stored);
            let (_, enc) = bicraft_opc::decode_text(&part.name, &part.data).map_err(|e| e.to_string())?;
            package.put(
                &name,
                bicraft_opc::encode_text(&bicraft_tmsl::write(new), enc),
                stored,
            );
            if data {
                done.notes.push(
                    "a PBIT holds no stored data: `data` replaced its queries' literal data only".into(),
                );
            }
        } else if let Some(part) = package.get(bicraft_pbix::DATA_MODEL) {
            let name = part.name.clone();
            let part = part.clone();
            if let Some((bytes, n)) = redact_data_model(&part, old, new, data, r, done)? {
                done.data_values = n;
                // (in the copy once it is written, and no more in memory)
                package.put_shared(&name, bytes);
            }
        }
    }
    let in_report = known_in_report(
        r,
        &known,
        package
            .parts
            .iter()
            .filter(|p| !p.is_deferred() && !is_data_model(&p.name) && !is_visual_code(&p.name))
            .filter_map(|p| text_part(&p.name, &p.data).map(|(t, _)| t.into())),
    );
    let mut parts = Vec::with_capacity(package.parts.len());
    let mut gone = Vec::new();
    for mut part in std::mem::take(&mut package.parts) {
        // (the seal of the last save, and the queries not applied yet)
        if [bicraft_pbix::SECURITY_BINDINGS, UNAPPLIED]
            .iter()
            .any(|n| part.name.eq_ignore_ascii_case(n))
        {
            gone.push(part.name.clone());
            continue;
        }
        let model_part =
            is_data_model(&part.name) || part.name.eq_ignore_ascii_case(bicraft_pbix::DATA_MODEL_SCHEMA);
        if !model_part && !part.is_deferred() {
            if is_mashup(&part.name) {
                let docs = mashup_m_documents(&part.data)?;
                let section = strip::section(&docs, new_model.as_ref());
                part.data = strip::mashup(&section, bindings_len(&part.data)?)?;
                let n = done.left_out.entry("queries").or_insert(0);
                *n = n.saturating_add(docs.len());
            } else if let Some(bytes) = r.placed(&part.name, || {
                let doc = doc_of(&part.name);
                redact_part(r, &in_report, &mut done.left_out, doc, &part.name, &part.data)
            }) {
                part.data = bytes;
            }
        } else if !model_part && r.plain.1 && is_picture(&part.name) {
            // (one too large to be read with the others)
            let bytes = part.bytes().map_err(|e| e.to_string())?;
            if let Some(bytes) = plain_picture(r, &part.name, &bytes, &mut done.left_out) {
                part = bicraft_opc::Part::new(&part.name, bytes, part.stored);
            }
        }
        parts.push(part);
    }
    package.parts = parts;
    for name in &gone {
        bicraft_pbix::forget_part(package, name);
    }
    done.removed.extend(gone);
    private.model = new_model;
    // (gone again when nothing comes to be in it)
    let made = out
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .map(|dir| bicraft_env::files::create_dirs(dir).map_err(|e| format!("{}: {e}", dir.display())));
    let _made = made.transpose()?;
    crate::save::replace_file_checked(out, package, None, None)?;
    Ok(vec![out.to_path_buf()])
}

fn redact_bim(
    private: &mut Session,
    r: &mut Redactor,
    path: &Path,
    out: &Path,
    data: bool,
    done: &mut Outcome,
) -> Result<Vec<PathBuf>, String> {
    let model = private.model.clone().ok_or("internal: no model")?;
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let (_, enc) = bicraft_opc::decode_text("model.bim", &bytes).map_err(|e| e.to_string())?;
    r.follow(Some(&model), &[]);
    r.collect_model(&model);
    r.freeze(Some(&model));
    let known = r.known(Some(&model));
    let new = copied_model(r, &known, &model, data, &|_| false, &mut done.left_out)?;
    let text = bicraft_tmsl::write(&new);
    if data {
        done.notes
            .push("a model.bim holds no stored data: `data` replaced its queries' literal data only".into());
    }
    private.model = Some(new);
    write_file(out, &bicraft_opc::encode_text(&text, enc))?;
    Ok(vec![out.to_path_buf()])
}

fn redact_project(
    private: &mut Session,
    r: &mut Redactor,
    path: &Path,
    out: &Path,
    data: bool,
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
    let files = project_files(&project.root, &pbip, &folders, project.model_format, done)?;
    let model_text = is_model_text;

    collect_project(r, &model, &files);
    r.freeze(Some(&model));
    let known = r.known(Some(&model));
    // the rows first: a table that has none in the project keeps those its query writes
    let rows = crate::redact_rows::newest(private, &model);
    let has_rows = matches!(&rows, Ok(Some(_)));
    let new = copied_model(r, &known, &model, data, &|_| has_rows, &mut done.left_out)?;

    // the model's files are written again whole: nothing of their own text is copied
    let definition = format!("{}/definition/", file_name(&model_dir));
    let mut whole: Vec<(String, String)> = Vec::new();
    if project.model_format == bicraft_pbip::ModelFormat::Tmdl {
        let documents = bicraft_tmdl::write_documents(&new);
        whole.extend(
            documents
                .into_iter()
                .map(|(rel, text)| (format!("{definition}{rel}"), text)),
        );
    } else {
        whole.push((
            format!("{}/model.bim", file_name(&model_dir)),
            bicraft_tmsl::write(&new),
        ));
    }
    let mut texts: Vec<Option<String>> = files.iter().map(|_| None).collect();

    let mut cache = None;
    match rows.and_then(|rows| {
        let Some(rows) = rows else { return Ok(None) };
        let without = rows.without.clone();
        let cache = project_cache(rows, &model, &new, data, &known, r, done)?;
        Ok(Some((cache, without)))
    }) {
        Ok(Some(((bytes, n), without))) => {
            done.data_values = n;
            cache = Some(bytes);
            done.notes.push(
                "the copy's .pbi folder holds only cache.abf, rebuilt from the redacted model with the \
                 newest rows of each table: local settings and editor state are not copied"
                    .into(),
            );
            if !without.is_empty() {
                let names: Vec<&str> = without.iter().map(String::as_str).collect();
                done.notes.push(format!(
                    "written without rows, since the project keeps none for them as they are defined now: {}",
                    crate::kept_rows::named(&names)
                ));
            }
        }
        Ok(None) => {
            done.notes
                .push("the source keeps no rows in its .pbi folder: the copy holds no data".into());
            if data {
                done.notes
                    .push("`data` replaced the queries' literal data only".into());
            }
        }
        Err(e) => done.notes.push(format!(
            "no .pbi/cache.abf was written ({}): the copy holds no data",
            r.text(&e)
        )),
    }

    // the other files
    let of_report = |f: &&ProjectFile| !model_text(&f.rel) && !is_visual_code(&f.rel);
    let in_report = known_in_report(
        r,
        &known,
        files
            .iter()
            .filter(of_report)
            .filter_map(|f| f.text.as_ref().map(|(t, _)| t.as_str().into())),
    );
    let mut plain: HashMap<&str, Vec<u8>> = HashMap::new();
    if r.plain.1 {
        // (a picture's own text goes with it)
        let named = |f: &&ProjectFile| is_picture(&f.rel) || f.rel.to_ascii_lowercase().ends_with(".svg");
        for f in files
            .iter()
            .filter(of_report)
            .filter(|f| f.text.is_none() || named(f))
        {
            let bytes = std::fs::read(&f.from).map_err(|e| format!("{}: {e}", f.from.display()))?;
            if let Some(new) = plain_picture(r, &f.rel, &bytes, &mut done.left_out) {
                plain.insert(&f.rel, new);
            }
        }
    }
    for (f, slot) in files.iter().zip(&mut texts) {
        if plain.contains_key(f.rel.as_str()) {
            continue;
        }
        if let Some((text, _)) = f
            .text
            .as_ref()
            .filter(|_| !model_text(&f.rel) && !is_visual_code(&f.rel))
        {
            *slot = Some(r.placed(&f.rel, || {
                redacted_document(r, &in_report, &mut done.left_out, Doc::Report, &f.rel, text)
            }));
        }
    }
    private.model = Some(new);
    let (dir, name) = crate::convert::project_target(out)?;
    crate::save::check_project_free(&dir, &name)?;
    let written = vec![
        dir.join(format!("{name}.pbip")),
        dir.join(format!("{name}.SemanticModel")),
        dir.join(format!("{name}.Report")),
    ];
    let renamed = |dir: &Path, rel: &str| -> PathBuf {
        let (top, rest) = rel.split_once('/').map_or((rel, None), |(t, r)| (t, Some(r)));
        let lower = top.to_ascii_lowercase();
        let suffix = [".pbip", ".SemanticModel", ".Report"]
            .into_iter()
            .find(|s| lower.ends_with(&s.to_ascii_lowercase()));
        let top = suffix.map_or_else(|| top.to_string(), |s| format!("{name}{s}"));
        rest.map_or_else(|| dir.join(&top), |r| dir.join(&top).join(r))
    };
    // (the folder is nobody else's yet, and is held: no file of it is held in its turn)
    let fill = |dir: &Path| -> Result<(), String> {
        let mut texts_of = bicraft_env::changes::Changes::new();
        for (f, new_text) in files.iter().zip(&texts) {
            let to = renamed(dir, &f.rel);
            if model_text(&f.rel) {
                continue;
            }
            if let Some(picture) = plain.get(f.rel.as_str()) {
                texts_of.write(to, picture.clone());
                continue;
            }
            match (&f.text, new_text) {
                (Some((old, enc)), text) => {
                    let text = rename_project(&f.rel, text.as_ref().unwrap_or(old), &old_name, &name);
                    texts_of.write(to, bicraft_opc::encode_text(&text, *enc));
                }
                (None, _) => {
                    bicraft_env::deadline::check().map_err(|e| e.to_string())?;
                    // (its content alone: a file marked read-only gives no such copy)
                    let copy = || -> std::io::Result<()> {
                        to.parent().map_or(Ok(()), std::fs::create_dir_all)?;
                        let from = &mut std::fs::File::open(&f.from)?;
                        std::io::copy(from, &mut std::fs::File::create(&to)?).map(drop)
                    };
                    copy().map_err(|e| format!("{}: {}", to.display(), bicraft_env::files::explain(&e)))?;
                }
            }
        }
        for (rel, text) in &whole {
            texts_of.write(renamed(dir, rel), text.as_bytes().to_vec());
        }
        texts_of.apply_new().map_err(|e| e.to_string())?;
        if let Some(bytes) = &cache {
            let bytes = &bytes.clone().into();
            let project =
                bicraft_pbip::locate(&dir.join(format!("{name}.pbip"))).map_err(|e| e.to_string())?;
            bicraft_pbip::write_cache_abf(&project, bytes)
                .map_err(|e| format!("the copy's .pbi/cache.abf cannot be written: {e}"))?;
        }
        Ok(())
    };
    // (all of the copy or none: a process stopped on the way leaves nothing of it)
    bicraft_pbip::copy_whole(&dir, &name, fill)
        .map_err(|e| format!("the copy could not be written (nothing was kept): {e}"))?;
    Ok(written)
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string()
}

/// A viewer's Redact a copy (`{action: "redact", data?, texts?, pictures?}`, [`crate::Session::export_view`]): the
/// saved file of `s` redacted by [`file_redact`] in a session of its own that writes under the
/// temporary folder; the copy is read back (a project as a ZIP of its folder) and the folder
/// removed, so nothing is written in the workspace. The answer is `file.redact`'s without `from`
/// and `out`: what was replaced and the check of the written bytes, never a path or an original
/// value.
pub(crate) fn redact_on(s: &Session, p: &Value) -> Result<crate::export_data::ViewExport, String> {
    allow(p, &["data", "texts", "pictures"])?;
    let asked = |k: &str| opt_bool(p, k).map(|b| b.unwrap_or(false));
    let (data, texts, pictures) = (asked("data")?, asked("texts")?, asked("pictures")?);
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
            &json!({"path": source, "out": to.display().to_string(), "data": data,
                    "texts": texts, "pictures": pictures}),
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
            "texts",
            "pictures",
            "removed_parts",
            "verified",
            "left_out",
            "check",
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

/// A project's `.pbi/cache.abf` with its newest rows and the redacted model `new` of `model` (aligned
/// with the backup's own model first, as a conversion does), and the number of data values replaced.
fn project_cache(
    rows: crate::redact_rows::Rows,
    model: &SemanticModel,
    new: &SemanticModel,
    data: bool,
    known: &Known,
    r: &mut Redactor,
    done: &mut Outcome,
) -> Result<(Vec<u8>, usize), String> {
    let held = bicraft_pbix::read_data_model(&rows.bytes).map_err(|e| format!("it cannot be read: {e}"))?;
    // the partitions the rows were read by are the backup's, not the project's files'
    let new = if rows.model == *model {
        new.clone()
    } else {
        let log = r.log.take();
        let shaped = copied_model(r, known, &rows.model, data, &|_| true, &mut Removed::new());
        r.log.replace(log);
        shaped?
    };
    let new = crate::convert::align_with_cache(&new, &held);
    let part = bicraft_opc::Part::shared(bicraft_pbix::DATA_MODEL, rows.bytes);
    match redact_data_model(&part, &held, &new, data, r, done)? {
        Some(written) => Ok(written),
        None => Ok((
            part.bytes().map_err(|e| e.to_string())?.into_owned(),
            r.data.len(),
        )),
    }
}

/// [`write_data_model`] of the model `new` in place of `old`, without what the backup keeps of deleted
/// rows; `None`: it stays as it is.
fn redact_data_model(
    part: &bicraft_opc::Part,
    old: &SemanticModel,
    new: &SemanticModel,
    data: bool,
    r: &mut Redactor,
    done: &mut Outcome,
) -> Result<Option<(Vec<u8>, usize)>, String> {
    let limits = bicraft_pbix::DataModelLimits::default();
    done.room(part)?;
    // (only to be told before anything is written: the write counts its own, by ranges)
    done.memory.set(0);
    // (the check says it when the data does not read)
    let unused = crate::redact_rows::unused_texts(part, old).unwrap_or_default();
    let mut again: Vec<String> = unused.into_iter().map(|(t, _)| t).collect();
    again.dedup();
    let written = if data || old != new || !again.is_empty() {
        let (bytes, n, kept) = write_data_model(part, new, data, &again, r, done.pool)?;
        done.unchecked.extend(kept.into_iter().map(|t| ("data_kept", t)));
        Some((bytes, n))
    } else {
        None
    };
    bicraft_mem::give_back();
    done.room(part)?;
    let bytes = match &written {
        Some(_) => std::borrow::Cow::default(),
        None => part.bytes().map_err(|e| e.to_string())?,
    };
    // the files that a deleted table or column left
    let now = written.as_ref().map_or(&*bytes, |(b, _)| b.as_slice());
    let written = match bicraft_pbix::metadata_save::without_unlisted_files(now, &limits) {
        Ok(Some(clean)) => Some((clean, r.data.len())),
        // (the check tells those that stay)
        Ok(None) | Err(_) => written,
    };
    let now = written.as_ref().map_or(&*bytes, |(b, _)| b.as_slice());
    match bicraft_pbix::metadata_save::without_deleted_rows(now, &limits) {
        Ok(Some(clean)) => Ok(Some((clean, r.data.len()))),
        Ok(None) => Ok(written),
        Err(_) => {
            done.unchecked.insert(("old_rows", "DataModel".into()));
            Ok(written)
        }
    }
}

/// A `DataModel` (a PBIX part or a project's `cache.abf`) with the redacted model: each table
/// whose (redacted) query changed keeps its stored rows; with `data`, every import and
/// calculated table's stored text values are replaced. The tables `again` are written again with
/// the values their rows have. Returns its bytes, the number of distinct data values replaced and, with
/// `data`, the tables whose texts were kept.
fn write_data_model(
    part: &bicraft_opc::Part,
    model: &SemanticModel,
    data: bool,
    again: &[String],
    r: &mut Redactor,
    pool: Option<&'static bicraft_mem::Pool>,
) -> Result<(Vec<u8>, usize, Vec<String>), String> {
    let pool = pool.unwrap_or_else(bicraft_mem::global);
    let at = StoredPart::of(part);
    let (memory, editor) = WriteMemory::open(pool, part, &at)?;
    let count = |table: &str, column: &str, values: Again<'_>| memory.written_again(table, column, values);
    let editor = editor.with_count(&count);
    let ends = |out: bicraft_opc::FileBytes| {
        at.settled()?;
        out.into_vec().map_err(|e| e.to_string())
    };
    let import: Vec<String> = model
        .tables
        .iter()
        .filter(|t| {
            !t.partitions.is_empty()
                && t.partitions.iter().all(|p| {
                    crate::mquery::is_m(&p.source_type)
                        || is_calculated(&p.source_type)
                        || p.source_type.eq_ignore_ascii_case("policyRange")
                })
                && editor.row_count(&t.name).ok().flatten().is_some()
        })
        .map(|t| t.name.clone())
        .collect();
    // (the names of a calculation group's items are the model's)
    let holds_texts = |t: &&bicraft_model::Table| {
        let group = |p: &bicraft_model::Partition| p.source_type.eq_ignore_ascii_case("calculationGroup");
        !import.contains(&t.name)
            && !t.partitions.iter().any(group)
            && editor.row_count(&t.name).ok().flatten().is_some_and(|n| n > 0)
            && t.columns
                .iter()
                .any(|c| c.data_type == bicraft_model::DataType::String && !c.is_row_number())
    };
    let kept: Vec<String> = if data {
        let of = model.tables.iter().filter(holds_texts);
        of.map(|t| t.name.clone()).collect()
    } else {
        Vec::new()
    };
    let refresh: Vec<String> = if data {
        import.clone()
    } else {
        import.iter().filter(|t| again.contains(t)).cloned().collect()
    };
    let changes = editor.changes_refreshing(model, &refresh);
    if changes.is_empty() {
        let out = editor
            .into_refreshed(model, StructuralData::default(), &[], &[], None)
            .map_err(|e| e.to_string())?;
        return Ok((ends(out)?, r.data.len(), kept));
    }
    let stored: Vec<String> = changes
        .replaced_tables
        .iter()
        .filter(|t| import.iter().any(|i| i.eq_ignore_ascii_case(t)))
        .cloned()
        .collect();
    // (the values of every table are held until all are replaced)
    let all = model.tables.iter().filter(|t| data && stored.contains(&t.name));
    let sizes = all
        .flat_map(|t| t.columns.iter().map(|c| editor.stored_size(&t.name, &c.name)))
        .flatten()
        .map(|(rows, dictionary)| crate::write_memory::read_bytes(rows, dictionary));
    let values = pool.reserve(bicraft_mem::Class::Io, sizes.fold(0, usize::saturating_add));
    let _values = values.map_err(|e| format!("the values to replace need memory {e}"))?;
    let ld = crate::pbix_struct::Load {
        stored,
        pool: Some(pool),
        // (each table is encoded once it is read, unless its values are to be replaced)
        memory: (!data).then_some(&memory),
        ..crate::pbix_struct::Load::files(None)
    };
    let mut g = crate::pbix_struct::gather(&changes, model, &editor, part, &ld)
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
    let room = memory.encoding(&g.data, &g.encoded, &g.model, &editor, &refresh)?;
    let out = editor
        .with_encoding_room(room)
        .with_encoded(g.encoded)
        .into_refreshed(&g.model, g.data, &g.partitions, &refresh, None)
        .map_err(|e| e.to_string())?;
    Ok((ends(out)?, r.data.len(), kept))
}

// ---------------------------------------------------------------------------------------------
// The check of the written copy
// ---------------------------------------------------------------------------------------------

/// Whether two JSON values differ by their strings only.
fn same_shape(r: &Redactor, a: &Value, b: &Value, depth: usize) -> bool {
    if depth > 200 {
        return true;
    }
    match (a, b) {
        (Value::String(_), Value::String(_)) => true,
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_shape(r, a, b, depth + 1))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(k, x)| {
                    let y = b.get(k).or_else(|| b.get(&r.key(k)?));
                    y.is_some_and(|y| same_shape(r, x, y, depth + 1))
                })
        }
        (a, b) => a == b,
    }
}

/// The objects of a model, by name: a table written again may come after the others.
fn outline(m: &SemanticModel) -> Vec<String> {
    let mut out: Vec<String> = m.expressions.iter().map(|e| format!("q {}", e.name)).collect();
    for t in &m.tables {
        out.push(format!("t {}", t.name));
        out.extend(
            t.columns
                .iter()
                .filter(|c| !c.is_row_number())
                .map(|c| format!("c {}\n{}", t.name, c.name)),
        );
        out.extend(
            t.measures
                .iter()
                .map(|x| format!("m {}\n{} = {}", t.name, x.name, x.expression.trim())),
        );
    }
    out.extend(m.roles.iter().map(|x| format!("r {}", x.name)));
    out.push(format!("{} relationships", m.relationships.len()));
    out.sort_unstable();
    out
}

/// Opens the copy again, compares it with what was meant and searches its bytes; returns the
/// bytes searched. `private` holds the redacted model and the source's report; `out` is the path as it was
/// asked for, which a server's session resolves under its root.
fn check(
    s: &Session,
    private: &Session,
    r: &Redactor,
    out: &str,
    written: &[PathBuf],
    data: bool,
    done: &mut Outcome,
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
            if !same_shape(r, &a, &b, 0) {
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
    search_again(r, &again, done)?;
    // (what the writing took is not to stay beside what the reading does)
    bicraft_mem::give_back();
    let scanned = verify(r, again.model.as_ref(), written, done)?;
    bicraft_mem::give_back();
    look_at_all(r, &again, written, data, done)?;
    Ok(scanned)
}

/// Reads the finished copy once more and lists what it says that is not known to be harmless
/// ([`crate::redact_audit`]).
fn look_at_all(
    r: &Redactor,
    again: &Session,
    written: &[PathBuf],
    data: bool,
    done: &mut Outcome,
) -> Result<(), String> {
    let mut known = r.known(again.model.as_ref());
    let mut parts: Vec<(String, std::borrow::Cow<'_, [u8]>)> = Vec::new();
    match &again.source {
        Some(Source::Package { package, .. }) => {
            for p in &package.parts {
                let bytes = if p.is_deferred() && !is_data_model(&p.name) {
                    // (too large to be read, and said to be unknown)
                    Default::default()
                } else {
                    p.bytes().map_err(|e| e.to_string())?
                };
                parts.push((p.name.clone(), bytes));
            }
        }
        Some(Source::Project { .. }) => {
            // (as they were written: `red.pbip` alone names `./red.pbip`)
            let root = written.first().and_then(|w| w.parent());
            let root = root.unwrap_or(Path::new(""));
            let mut files = Vec::new();
            for w in written {
                collect_files(w, &mut files);
            }
            for f in files {
                let bytes = std::fs::read(&f).map_err(|e| format!("{}: {e}", f.display()))?;
                parts.push((relative(root, &f)?, bytes.into()));
            }
        }
        _ => {}
    }
    // the names first: what refers to them is no text of its own
    for (name, bytes) in &parts {
        if !is_visual_code(name)
            && !is_model_text(name)
            && let Some(v) = text_part(name, bytes).and_then(|(t, _)| nested_json(&t))
        {
            let mut names = Vec::new();
            Audit::names_in(&v, &mut names, 0);
            names.iter().for_each(|n| known.add_name(n));
        }
    }
    let mut audit = Audit::new(&known, data);
    if let Some(m) = &again.model {
        audit.model(m);
    }
    if !parts.is_empty() {
        audit.files(parts.iter().map(|(n, _)| n.clone()));
    }
    for (name, bytes) in &parts {
        let model_part = name.eq_ignore_ascii_case(bicraft_pbix::DATA_MODEL_SCHEMA);
        if is_data_model(name) || name.to_ascii_lowercase().ends_with("cache.abf") {
            let Some(m) = &again.model else { continue };
            let limits = bicraft_pbix::DataModelLimits::default();
            // (by ranges; a part that is not read so is decompressed)
            let whole: &[u8] = bytes;
            let source = &whole;
            let stored = StoredModel::open(source, &limits);
            match &stored {
                Ok(stored) => {
                    let data = |f: &bicraft_abf::FileEntry| stored.data(f);
                    audit.backup(name, (stored.sqlitedb(), stored.files()), &data, m);
                }
                Err(_) => {
                    let read = bicraft_pbix::read_data_model_keeping(bytes, &limits);
                    let abf = read.ok().and_then(|(_, abf)| abf);
                    let abf = abf.as_deref().and_then(|abf| bicraft_abf::Abf::parse(abf).ok());
                    match abf.as_ref().and_then(|abf| Some((abf, abf.metadata_sqlitedb()?))) {
                        Some((abf, db)) => {
                            let data = |f: &bicraft_abf::FileEntry| abf.data(f).map(<[u8]>::to_vec);
                            audit.backup(name, (db, abf.files()), &data, m);
                        }
                        None => {
                            done.unchecked.insert(("data_unread", name.clone()));
                        }
                    }
                }
            }
            drop(stored);
            bicraft_mem::give_back();
            let editor = DataModelEditor::open_stored(source, &limits);
            let Ok(editor) = editor.or_else(|_| DataModelEditor::open(bytes, &limits)) else {
                done.unchecked.insert(("data_unread", name.clone()));
                continue;
            };
            for t in &m.tables {
                match editor.row_count(&t.name) {
                    Ok(Some(n)) if n > 0 => audit.rows(t),
                    Ok(_) => {}
                    // (rows that cannot be counted may be there)
                    Err(_) => {
                        done.unchecked.insert(("data_unread", t.name.clone()));
                    }
                }
            }
        } else if is_mashup(name) {
            // (it is written anew: its queries were looked at with the model's)
            let docs = mashup_m_documents(bytes)?;
            let section = docs.first().map_or("", String::as_str);
            if *bytes != strip::mashup(section, bindings_len(bytes)?)? {
                done.unchecked.insert(("part_unread", name.clone()));
            }
        } else if !model_part {
            audit.part(name, bytes);
        }
    }
    done.kept.extend(audit.kept);
    done.unchecked.extend(audit.doubts);
    Ok(())
}

/// Collects the finished copy as a source is collected: a value found at a secret's place, or that reads
/// as one, is a survivor, whatever the redaction believes. What could not be settled goes to `done`.
fn search_again(r: &Redactor, again: &Session, done: &mut Outcome) -> Result<(), String> {
    let mut found = Redactor::default();
    match (&again.source, &again.model) {
        (Some(Source::Package { package, .. }), m) => collect_package(&mut found, m.as_ref(), package)?,
        (Some(Source::Project { project, path }), Some(m)) => {
            let model_dir = project.semantic_model.clone().ok_or("the project has no model")?;
            let mut folders = vec![model_dir.as_path()];
            folders.extend(project.report.as_deref());
            let mut left = Outcome::default();
            // (from the project's folder, as the model's: `red.pbip` alone names `./red.pbip`)
            let pbip = path
                .file_name()
                .map_or_else(|| path.clone(), |n| project.root.join(n));
            let files = project_files(&project.root, &pbip, &folders, project.model_format, &mut left)?;
            collect_project(&mut found, m, &files);
        }
        (_, Some(m)) => {
            found.follow(Some(m), &[]);
            found.collect_model(m);
        }
        _ => {}
    }
    let kinds: HashMap<&str, &str> = found.by_kind.iter().map(|(k, p)| (p.as_str(), *k)).collect();
    let mut all: Vec<(&String, &String)> = found.map.iter().chain(&found.local).collect();
    all.sort_unstable();
    for (value, placeholder) in all {
        let kind = kinds.get(placeholder.as_str()).copied().unwrap_or("value");
        if !r.names.iter().any(|n| n.contains(value.as_str())) {
            return Err(format!("a {kind} survives in the copy"));
        }
        done.unchecked.insert(("in_a_name", kind.to_string()));
    }
    if r.named_credential {
        done.unchecked.insert(("in_a_name", "credential".into()));
    }
    // (what a query left open went with the queries)
    let open = std::mem::take(&mut found.unsettled).into_iter();
    done.unchecked
        .extend(open.filter(|(code, _)| UNCHECKED.iter().any(|(c, _)| c == code)));
    Ok(())
}

/// Searches every written byte for the collected values; returns the bytes scanned.
fn verify(
    r: &Redactor,
    model: Option<&SemanticModel>,
    written: &[PathBuf],
    done: &mut Outcome,
) -> Result<u64, String> {
    let kinds: HashMap<&str, &str> = r.by_kind.iter().map(|(k, p)| (p.as_str(), *k)).collect();
    let needles = |code: bool| {
        let all = r.map.iter().filter_map(|(k, p)| {
            let kind = kinds.get(p.as_str()).copied().unwrap_or("value");
            // a visual's code names public addresses and its author; a credential in it is another
            // matter
            (k.len() >= MIN_SUBSTRING && (!code || matches!(kind, "credential" | "connection")))
                .then_some((k, kind))
        });
        let spelled = all.flat_map(|(k, kind)| {
            [k.clone(), escaped(k)].into_iter().flat_map(move |text| {
                let wide = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                [(text.into_bytes(), kind), (wide, kind)]
            })
        });
        crate::redact_values::Values::new(spelled)
    };
    let (everywhere, in_code) = (needles(false), needles(true));
    let mut scanned = 0u64;
    let longest = everywhere.longest();
    let mut scan = |what: &str, bytes: &[u8], again: usize| -> Result<(), String> {
        scanned = scanned.saturating_add(bytes.len().saturating_sub(again) as u64);
        let values = if is_visual_code(what) {
            &in_code
        } else {
            &everywhere
        };
        if let Some((_, _, kind)) = values.next(bytes, 0) {
            let hint = if what.contains("DataModel") || what.contains("cache.abf") {
                " (it is in the stored data: run with data: true)"
            } else {
                ""
            };
            return Err(format!("a redacted {kind} survives in {what}{hint}"));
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
            scan(&label, &bytes, 0)?;
        }
        if name == "cache.abf" {
            let part = bicraft_opc::Part::new("cache.abf", bytes, true);
            verify_data("cache.abf", &part, model, (&mut scan, longest), done)?;
        } else if is_pkg {
            let pkg = bicraft_opc::Package::read_bytes(&bytes).map_err(|e| e.to_string())?;
            drop(bytes);
            for part in &pkg.parts {
                scan(&format!("part {}", part.name), part.name.as_bytes(), 0)?;
                scan(&format!("part {}", part.name), &part.data, 0)?;
                if is_data_model(&part.name) {
                    verify_data("DataModel", part, model, (&mut scan, longest), done)?;
                }
                if is_mashup(&part.name) {
                    walk_mashup(&part.data, &mut |name, data| {
                        scan(&format!("the DataMashup part's {name}"), data, 0)?;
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

/// Searches bytes, given what they are, of which so many first ones were searched already; an error names a survivor.
type Scan<'a> = dyn FnMut(&str, &[u8], usize) -> Result<(), String> + 'a;

/// Searches a written `DataModel` with `scan`: its backup, and the texts of its columns, which the
/// backup may hold compressed. No value searched for has more bytes than `longest`. What does not read is told in `done`.
fn verify_data(
    name: &str,
    part: &bicraft_opc::Part,
    model: Option<&SemanticModel>,
    (scan, longest): (&mut Scan<'_>, usize),
    done: &mut Outcome,
) -> Result<(), String> {
    let limits = bicraft_pbix::DataModelLimits::default();
    let what = format!("the decompressed {name}");
    // (some megabytes at a time, unless the part is not read so)
    let bytes = part.bytes().map_err(|e| e.to_string())?;
    let source = &&*bytes;
    let by_ranges = StoredModel::open(source, &limits).ok().and_then(|stored| {
        // (a value that two pieces share is whole in the second one)
        let over = longest.saturating_sub(1);
        let searched = stored.each_window(over, &mut |bytes, again| scan(&what, bytes, again));
        Some((
            searched.ok()?,
            crate::redact_rows::metadata_texts(stored.sqlitedb()),
        ))
    });
    let records = match by_ranges {
        Some((searched, records)) => {
            searched?;
            records
        }
        None => {
            let Ok((_, Some(abf))) = bicraft_pbix::read_data_model_keeping(&bytes, &limits) else {
                done.unchecked.insert(("data_unread", name.into()));
                return Ok(());
            };
            scan(&what, &abf, 0)?;
            let abf = bicraft_abf::Abf::parse(&abf).map_err(|e| e.to_string());
            abf.and_then(|abf| {
                let db = abf.metadata_sqlitedb().ok_or("no metadata.sqlitedb")?;
                crate::redact_rows::metadata_texts(db)
            })
        }
    };
    drop(bytes);
    match records {
        Ok(all) => {
            for (table, text) in all {
                let sure = |k: &str| matches!(k, "credential" | "connection" | "url" | "account");
                if secrets_in(&text, Text::Code)
                    .iter()
                    .any(|(v, k)| sure(k) && !is_plain_word(v))
                {
                    done.unchecked.insert(("metadata_record", table));
                }
            }
        }
        Err(_) => {
            done.unchecked.insert(("data_unread", name.into()));
        }
    }
    let Some(model) = model else { return Ok(()) };
    let mut survivor = None;
    // (the blocks are decompressed as the columns are read)
    let store = crate::preview::open_part(part);
    let read = store.and_then(|store| {
        crate::redact_rows::texts(&store, model, &mut |table, column, all, unused| {
            if unused {
                done.unchecked.insert(("old_rows", format!("{table}[{column}]")));
            }
            scan(&format!("the {name}'s stored texts"), all.as_bytes(), 0)
                .inspect_err(|e| survivor = Some(e.clone()))
        })
    });
    match (survivor, read) {
        (Some(e), _) => Err(e),
        (None, Err(_)) => {
            done.unchecked.insert(("data_unread", name.into()));
            Ok(())
        }
        (None, Ok(())) => Ok(()),
    }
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
    let sql = r
        .sql_names(m, own)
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

#[cfg(test)]
mod memory_tests {
    use super::*;

    /// Cleaning and searching the stored rows asks for what is read of them at once, not for the whole of them twice (G506).
    #[test]
    fn the_stored_rows_are_counted_as_they_are_read() {
        let dir = crate::tempdir::TempDir::new("redact-room");
        let (_, path, _) = crate::whole_reads_tests::stock(&dir, 400_000);
        let package = bicraft_opc::Package::open(&path).unwrap();
        let part = package.get(bicraft_pbix::DATA_MODEL).unwrap();
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        pool.set_limit(Some(1 << 30));
        let mut done = Outcome {
            memory: pool.empty(bicraft_mem::Class::Io),
            ..Outcome::default()
        };
        done.room(part).unwrap();
        let bytes = part.bytes().unwrap();
        let backup = bicraft_pbix::structural::backup_size(&bytes).unwrap() as usize;
        let (asked, whole) = (done.memory.bytes(), (bytes.len() + backup) * 2);
        assert!(
            asked > bytes.len() * 2 && asked < whole - backup / 2,
            "{asked} of {whole}"
        );
    }
}
