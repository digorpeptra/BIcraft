//! `model.replace_dax`: find and replace inside the DAX the model stores (docs/gaps.md G144).
//!
//! Role: edit dax-expression model
//!
//! The expressions are those [`crate::dax_rename::model_sites`] lists: measures, calculated
//! columns and calculated tables by default; on request also calculation items (with their
//! format strings and a group's selection expressions), KPI expressions, user-defined functions,
//! dynamic format strings, detail rows expressions and row filters. The text is searched as text
//! (a literal or a regular expression of the `regex` crate, with `$1` / `${name}` groups in the
//! replacement), not as parsed DAX: a string literal or a comment matches too.
//!
//! Every changed expression is validated with the DAX binder against the model with all the
//! changes made. A preview changes nothing and lists each object with its expression before and
//! after, its match count and whether the new expression validates. Apply refuses when one of the
//! new expressions does not validate (unless `force`), naming the objects; otherwise it writes
//! every change as one edit, so one undo step, all or nothing.

use std::collections::HashSet;

use bicraft_model::SemanticModel;
use regex::{Regex, RegexBuilder};
use serde_json::{Value, json};

use crate::Session;
use crate::commands::model;
use crate::dax_rename::{DaxSite, model_sites, set_site_text};
use crate::edit::{Edit, apply, summarize};
use crate::params::{allow, force, opt_bool, str_param};

/// The kinds of expression `scope.kinds` names, with the [`DaxSite`] kinds each covers.
pub(crate) const KINDS: &[(&str, &[&str])] = &[
    ("measure", &["measure"]),
    ("calculated_column", &["calculated column"]),
    ("calculated_table", &["calculated table"]),
    (
        "calculation_item",
        &[
            "calculation item",
            "calculation item format string",
            "multiple or empty selection expression",
            "multiple or empty selection format string",
            "no selection expression",
            "no selection format string",
        ],
    ),
    ("kpi", &["kpi target", "kpi status", "kpi trend"]),
    ("function", &["function"]),
    ("format_string", &["format string expression"]),
    (
        "detail_rows",
        &["detail rows expression", "default detail rows expression"],
    ),
    ("row_filter", &["row filter"]),
];
/// The kinds searched without `scope.kinds`.
const DEFAULT_KINDS: &[&str] = &["measure", "calculated_column", "calculated_table"];
/// Longest `find` and `replace`, in characters.
const MAX_PATTERN_CHARS: usize = 10_000;
/// Longest expression a replacement may produce, in bytes.
const MAX_EXPRESSION_BYTES: usize = 1_000_000;
/// Most objects one call changes (narrow the scope for more).
pub(crate) const MAX_OBJECTS: usize = 10_000;
/// Most entries of each list of `scope` and of `objects`.
const MAX_LIST: usize = 10_000;
/// The compiled regular expression's size limit (bytes), so a hostile pattern is refused.
const REGEX_SIZE_LIMIT: usize = 1 << 20;
/// Objects named in a refusal message.
const MAX_IN_MESSAGE: usize = 20;
/// Most match spans listed per expression (the dialog's highlights).
const MAX_SPANS: usize = 1_000;

/// What `scope` keeps.
#[derive(Debug, Default)]
struct Scope {
    kinds: Vec<&'static str>,
    tables: Option<Vec<String>>,
    folders: Option<Vec<String>>,
    name: Option<String>,
}

fn string_list(v: &Value, key: &str) -> Result<Vec<String>, String> {
    let list = v
        .as_array()
        .ok_or_else(|| format!("`{key}` must be a list of strings"))?;
    if list.len() > MAX_LIST {
        return Err(format!("`{key}` lists at most {MAX_LIST} entries"));
    }
    list.iter()
        .map(|x| {
            x.as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("`{key}` must be a list of strings"))
        })
        .collect()
}

fn scope(p: &Value) -> Result<Scope, String> {
    let mut out = Scope {
        kinds: DEFAULT_KINDS.to_vec(),
        ..Scope::default()
    };
    let s = match p.get("scope") {
        None | Some(Value::Null) => return Ok(out),
        Some(v @ Value::Object(_)) => v,
        Some(_) => return Err("`scope` must be an object".into()),
    };
    allow(s, &["kinds", "tables", "display_folders", "name"]).map_err(|e| format!("scope: {e}"))?;
    if let Some(v) = s.get("kinds").filter(|v| !v.is_null()) {
        let names = string_list(v, "scope.kinds")?;
        if names.is_empty() {
            return Err("`scope.kinds` is empty".into());
        }
        let mut kinds = Vec::new();
        for n in &names {
            let k = KINDS
                .iter()
                .map(|(k, _)| *k)
                .find(|k| k.eq_ignore_ascii_case(n))
                .ok_or_else(|| {
                    format!(
                        "unknown kind `{n}` in `scope.kinds` (expected: {})",
                        KINDS.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(", ")
                    )
                })?;
            if !kinds.contains(&k) {
                kinds.push(k);
            }
        }
        out.kinds = kinds;
    }
    if let Some(v) = s.get("tables").filter(|v| !v.is_null()) {
        out.tables = Some(string_list(v, "scope.tables")?);
    }
    if let Some(v) = s.get("display_folders").filter(|v| !v.is_null()) {
        out.folders = Some(string_list(v, "scope.display_folders")?);
    }
    match s.get("name") {
        None | Some(Value::Null) => {}
        Some(Value::String(n)) if n.is_empty() => {}
        Some(Value::String(n)) => out.name = Some(n.to_lowercase()),
        Some(_) => return Err("`scope.name` must be a string".into()),
    }
    Ok(out)
}

/// The scope kind of a site.
fn kind_of(site: &DaxSite) -> Option<&'static str> {
    KINDS
        .iter()
        .find(|(_, covers)| covers.contains(&site.kind()))
        .map(|(k, _)| *k)
}

/// The display folder of the measure or column a site belongs to.
fn folder_of<'m>(m: &'m SemanticModel, site: &DaxSite) -> Option<&'m str> {
    let t = m.table(site.table())?;
    match (site.kind(), site.measure()) {
        (_, Some(measure)) => t.measure(measure)?.display_folder.as_deref(),
        ("measure", None) => t.measure(site.name())?.display_folder.as_deref(),
        ("calculated column", None) => t.column(site.name())?.display_folder.as_deref(),
        _ => None,
    }
}

/// Whether `folder` is `wanted` or inside it (`Sales\Totals` is inside `Sales`).
fn in_folder(folder: &str, wanted: &str) -> bool {
    let (f, w) = (folder.to_lowercase(), wanted.trim_matches('\\').to_lowercase());
    f == w || f.strip_prefix(&w).is_some_and(|rest| rest.starts_with('\\'))
}

fn in_scope(m: &SemanticModel, sc: &Scope, site: &DaxSite) -> bool {
    if !kind_of(site).is_some_and(|k| sc.kinds.contains(&k)) {
        return false;
    }
    if let Some(tables) = &sc.tables
        && !tables
            .iter()
            .any(|t| !site.table().is_empty() && t.eq_ignore_ascii_case(site.table()))
    {
        return false;
    }
    if let Some(folders) = &sc.folders {
        let Some(f) = folder_of(m, site) else {
            return false;
        };
        if !folders.iter().any(|w| in_folder(f, w)) {
            return false;
        }
    }
    if let Some(n) = &sc.name {
        let own = site.measure().unwrap_or(site.name());
        if !own.to_lowercase().contains(n.as_str()) {
            return false;
        }
    }
    true
}

/// An object as the result and `objects` name it: kind, table, name, owning measure (lower case).
type ObjectKey = (String, String, String, String);

fn object_key(site: &DaxSite) -> ObjectKey {
    (
        site.kind().to_string(),
        site.table().to_lowercase(),
        site.name().to_lowercase(),
        site.measure().unwrap_or_default().to_lowercase(),
    )
}

/// `objects`: the only objects to change (the preview's entries, as returned).
fn only(p: &Value) -> Result<Option<HashSet<ObjectKey>>, String> {
    let list = match p.get("objects") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(a)) => a,
        Some(_) => return Err("`objects` must be a list of {kind, table, name, measure?}".into()),
    };
    if list.len() > MAX_LIST {
        return Err(format!("`objects` lists at most {MAX_LIST} entries"));
    }
    let mut out = HashSet::new();
    for o in list {
        if !o.is_object() {
            return Err("`objects` must be a list of {kind, table, name, measure?}".into());
        }
        allow(o, &["kind", "table", "name", "measure"]).map_err(|e| format!("objects: {e}"))?;
        let get = |k: &str| -> Result<String, String> {
            match o.get(k) {
                Some(Value::String(s)) => Ok(s.to_lowercase()),
                None | Some(Value::Null) if k == "measure" || k == "table" => Ok(String::new()),
                _ => Err(format!("objects: each object needs `{k}` as a string")),
            }
        };
        out.insert((get("kind")?, get("table")?, get("name")?, get("measure")?));
    }
    Ok(Some(out))
}

/// The search: a compiled pattern, the replacement and how it is applied.
struct Search {
    re: Regex,
    replace: String,
    /// The replacement expands `$1`, `${name}` (regular expressions only).
    expand: bool,
    whole_word: bool,
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl Search {
    fn new(p: &Value) -> Result<Self, String> {
        let find = str_param(p, "find")?;
        if find.is_empty() {
            return Err("`find` must not be empty".into());
        }
        let replace = str_param(p, "replace")?;
        for (k, v) in [("find", find), ("replace", replace)] {
            if v.chars().count() > MAX_PATTERN_CHARS {
                return Err(format!("`{k}` is longer than {MAX_PATTERN_CHARS} characters"));
            }
        }
        let regex = opt_bool(p, "regex")?.unwrap_or(false);
        let match_case = opt_bool(p, "match_case")?.unwrap_or(false);
        let whole_word = opt_bool(p, "whole_word")?.unwrap_or(false);
        let pattern = if regex {
            find.to_string()
        } else {
            regex::escape(find)
        };
        let re = RegexBuilder::new(&pattern)
            .case_insensitive(!match_case)
            .size_limit(REGEX_SIZE_LIMIT)
            .dfa_size_limit(REGEX_SIZE_LIMIT)
            .nest_limit(64)
            .build()
            .map_err(|e| format!("`find` is not a valid regular expression: {e}"))?;
        Ok(Self {
            re,
            replace: replace.to_string(),
            expand: regex,
            whole_word,
        })
    }

    /// `text` with every match replaced; `None` without a match. Empty matches are skipped; a
    /// match next to a letter, digit or underscore is skipped with `whole_word`.
    fn run(&self, text: &str) -> Result<Option<Replaced>, String> {
        let mut out = String::new();
        let mut last = 0usize;
        let mut n = 0usize;
        let mut spans_before = Vec::new();
        let mut spans_after = Vec::new();
        for caps in self.re.captures_iter(text) {
            let Some(m) = caps.get(0) else { continue };
            if m.is_empty() {
                continue;
            }
            if self.whole_word {
                let before = text.get(..m.start()).and_then(|s| s.chars().next_back());
                let after = text.get(m.end()..).and_then(|s| s.chars().next());
                if before.is_some_and(word_char) || after.is_some_and(word_char) {
                    continue;
                }
            }
            out.push_str(text.get(last..m.start()).unwrap_or_default());
            let at = out.len();
            if self.expand {
                caps.expand(&self.replace, &mut out);
            } else {
                out.push_str(&self.replace);
            }
            if spans_before.len() < MAX_SPANS {
                spans_before.push([m.start(), m.end()]);
                spans_after.push([at, out.len()]);
            }
            last = m.end();
            n = n.saturating_add(1);
            if out.len() > MAX_EXPRESSION_BYTES {
                return Err(format!(
                    "a replaced expression would be longer than {MAX_EXPRESSION_BYTES} bytes"
                ));
            }
        }
        if n == 0 {
            return Ok(None);
        }
        out.push_str(text.get(last..).unwrap_or_default());
        if out.len() > MAX_EXPRESSION_BYTES {
            return Err(format!(
                "a replaced expression would be longer than {MAX_EXPRESSION_BYTES} bytes"
            ));
        }
        Ok(Some(Replaced {
            text: out,
            matches: n,
            spans_before,
            spans_after,
        }))
    }
}

/// An expression with its matches replaced.
struct Replaced {
    text: String,
    matches: usize,
    /// Byte ranges of the matches in the expression before, and of their replacements after.
    spans_before: Vec<[usize; 2]>,
    spans_after: Vec<[usize; 2]>,
}

/// One changed expression.
struct Change {
    site: DaxSite,
    after: Replaced,
    valid: bool,
    diagnostics: Vec<bicraft_dax::Diagnostic>,
    /// The errors left are all errors the expression had before.
    was_broken: bool,
}

/// The errors of `ds`, by code and message (their places move with the replacement).
fn errors(ds: &[bicraft_dax::Diagnostic]) -> Vec<(&str, &str)> {
    ds.iter()
        .filter(|d| d.severity == bicraft_dax::Severity::Error)
        .map(|d| (d.code, d.message.as_str()))
        .collect()
}

impl Change {
    fn to_json(&self) -> Value {
        let mut v = self.site.to_json();
        if let Some(o) = v.as_object_mut() {
            o.insert("label".into(), json!(self.site.label()));
            o.insert("matches".into(), json!(self.after.matches));
            o.insert("before".into(), json!(self.site.text()));
            o.insert("after".into(), json!(self.after.text));
            o.insert("spans_before".into(), json!(self.after.spans_before));
            o.insert("spans_after".into(), json!(self.after.spans_after));
            o.insert("valid".into(), json!(self.valid));
            if !self.diagnostics.is_empty() {
                o.insert("diagnostics".into(), json!(self.diagnostics));
            }
        }
        v
    }
}

/// The rules `model.validate` holds an object of `kind` to.
fn expr_kind(kind: &str) -> bicraft_dax::ExprKind {
    match kind {
        "measure" => bicraft_dax::ExprKind::Measure,
        "calculated column" => bicraft_dax::ExprKind::CalculatedColumn,
        "calculated table" => bicraft_dax::ExprKind::CalculatedTable,
        _ => bicraft_dax::ExprKind::Expression,
    }
}

/// Validates each new expression against `next` (the model with every change made), and says of
/// an invalid one whether it was already so in `before`, with no error it did not have.
fn validate(before: &SemanticModel, next: &SemanticModel, changes: &mut [Change]) {
    let mut checker = bicraft_dax::Validator::new(next);
    let mut old = bicraft_dax::Validator::new(before);
    for c in changes.iter_mut() {
        let kind = expr_kind(c.site.kind());
        let v = if c.site.is_function() {
            bicraft_dax::udf::validate_function(c.site.name(), &c.after.text, Some(next))
        } else {
            let mut v = checker.validate_as(&c.after.text, c.site.home(), kind);
            // a model object's DAX refuses the query-only INFO functions, as `edit::apply` does
            let info = bicraft_dax::query_only_info_calls(&c.after.text);
            if !info.is_empty() {
                v.valid = false;
                v.diagnostics.extend(info);
            }
            v
        };
        c.valid = v.valid;
        c.diagnostics = v.diagnostics;
        if !c.valid && !c.site.is_function() {
            let had = old.validate_as(c.site.text(), c.site.home(), kind).diagnostics;
            let had = errors(&had);
            let left = errors(&c.diagnostics);
            c.was_broken = !left.is_empty() && left.iter().all(|e| had.contains(e));
        }
    }
}

/// The refusal of an apply whose new expressions do not all validate.
fn refusal(changes: &[Change]) -> String {
    let bad: Vec<&Change> = changes.iter().filter(|c| !c.valid && !c.was_broken).collect();
    let listed: Vec<String> = bad
        .iter()
        .take(MAX_IN_MESSAGE)
        .map(|c| format!("{}: {}", c.site.label(), summarize(&c.diagnostics)))
        .collect();
    let more = bad.len().saturating_sub(MAX_IN_MESSAGE);
    let tail = if more > 0 {
        format!("; and {more} more")
    } else {
        String::new()
    };
    format!(
        "the replacement leaves {} invalid DAX expression(s), nothing was changed: {}{tail} \
         (exclude them with `objects`, or pass \"force\": true to apply anyway)",
        bad.len(),
        listed.join("; ")
    )
}

/// `model.replace_dax {find, replace, regex?, match_case?, whole_word?, scope?, objects?,
/// preview?, force?}`.
pub(crate) fn replace_dax(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "find",
            "replace",
            "regex",
            "match_case",
            "whole_word",
            "scope",
            "objects",
            "preview",
            "force",
        ],
    )?;
    let search = Search::new(p)?;
    let sc = scope(p)?;
    let only = only(p)?;
    let preview = opt_bool(p, "preview")?.unwrap_or(false);
    let force = force(p)?;
    let m = model(s)?;
    let mut changes: Vec<Change> = Vec::new();
    for site in model_sites(m) {
        if !in_scope(m, &sc, &site) {
            continue;
        }
        if let Some(only) = &only
            && !only.contains(&object_key(&site))
        {
            continue;
        }
        if let Some(after) = search.run(site.text())? {
            if changes.len() >= MAX_OBJECTS {
                return Err(format!(
                    "more than {MAX_OBJECTS} expressions match: narrow `scope` and run it again"
                ));
            }
            changes.push(Change {
                site,
                after,
                valid: true,
                diagnostics: Vec::new(),
                was_broken: false,
            });
        }
    }
    let mut next = m.clone();
    for c in &changes {
        if !set_site_text(&mut next, &c.site, c.after.text.clone()) {
            return Err(format!("internal: {} could not be written", c.site.label()));
        }
    }
    validate(m, &next, &mut changes);
    let total: usize = changes.iter().map(|c| c.after.matches).sum();
    let invalid = changes.iter().filter(|c| !c.valid).count();
    let objects: Vec<Value> = changes.iter().map(Change::to_json).collect();
    let mut result = json!({
        "preview": preview,
        "objects": objects,
        "changed": if preview { 0 } else { changes.len() },
        "matches": total,
        "invalid": invalid,
    });
    if preview || changes.is_empty() {
        return Ok(result);
    }
    if changes.iter().any(|c| !c.valid && !c.was_broken) && !force {
        return Err(refusal(&changes));
    }
    let mut warnings: Vec<Value> = Vec::new();
    if invalid > 0 {
        warnings.extend(changes.iter().filter(|c| !c.valid).map(|c| {
            if c.was_broken {
                json!(format!(
                    "still invalid, for errors it had before: {}: {}",
                    c.site.label(),
                    summarize(&c.diagnostics)
                ))
            } else {
                json!(format!("applied with invalid DAX (force): {}", c.site.label()))
            }
        }));
    }
    let out = apply(s, &json!({}), |m| {
        *m = next;
        Ok(Edit::new(json!({})))
    })?;
    if let Some(w) = out.get("warnings").and_then(Value::as_array) {
        warnings.extend(w.iter().cloned());
    }
    if let Some(o) = result.as_object_mut() {
        o.insert("warnings".into(), json!(warnings));
    }
    Ok(result)
}
