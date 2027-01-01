//! What the server answers for one document: diagnostics, completion, hover, signature help, go
//! to definition and formatting. Each comes from the check the app runs on the same text, never
//! a second implementation: `tmdl.check` (the TMDL view's Problems), `dax.validate` and
//! `dax.validate_query` (the DAX binder), `m.validate`, `m.complete`, `m.hover` and `m.signature`
//! (the Advanced editor), the formula bar's DAX completion and signature help
//! (`bicraft-daxlang` over `dax.functions` and the model's names), `dax.format` and `m.format`.
//! This module turns their offsets into the protocol's positions.
//! Role: complete dax-expression m-expression tmdl (cli)

use std::borrow::Cow;
use std::collections::HashMap;

use bicraft_dax::deps::ObjectRef;
use bicraft_daxlang as dax;
use bicraft_engine::Session;
use bicraft_model::SemanticModel;
use serde_json::{Value, json};

use crate::bim;
use crate::embedded::{self, Code, Embedded};
use crate::functions;
use crate::position::{self, Pos, range};
use crate::project::{Kind, Place, Project};

/// A document's language, from its file's extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Dax,
    M,
    Tmdl,
    /// A `model.bim`: checked, and read in place of the saved file.
    Bim,
}

impl Lang {
    /// `.dax`, `.m` / `.pq` / `.pqm`, `.tmdl`, `.bim` (any case); `None` for any other file.
    pub fn of(path: &str) -> Option<Lang> {
        let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
        match ext.as_str() {
            "dax" => Some(Lang::Dax),
            "m" | "pq" | "pqm" => Some(Lang::M),
            "tmdl" => Some(Lang::Tmdl),
            "bim" => Some(Lang::Bim),
            _ => None,
        }
    }
}

/// A document as the features read it.
pub struct Doc<'a> {
    pub lang: Lang,
    pub text: &'a str,
    /// Its path relative to the project's `definition/` folder (a TMDL file of it).
    pub file: Option<&'a str>,
}

/// The DAX functions and keywords of `dax.functions`, for completion, hover and signature help.
#[derive(Default, Clone)]
pub struct Functions {
    pub funcs: Vec<dax::Func>,
    pub keywords: Vec<String>,
}

fn arr(v: Option<&Value>) -> &[Value] {
    v.and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn field<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

fn num(v: &Value, k: &str) -> Option<usize> {
    v.get(k)
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
}

/// Runs a read-only command of the engine on `s`.
fn run(s: &Session, id: &str, params: Value) -> Result<Value, String> {
    s.execute_shared(id, &params, None)
}

impl Functions {
    /// Reads `dax.functions` (as the formula bar does).
    pub fn load(s: &Session) -> Functions {
        let Ok(v) = run(s, "dax.functions", json!({})) else {
            return Functions::default();
        };
        let funcs = arr(v.get("functions"))
            .iter()
            .filter_map(|f| {
                Some(dax::Func {
                    name: field(f, "name")?.to_string(),
                    signature: field(f, "signature").unwrap_or_default().to_string(),
                    params: arr(f.get("params"))
                        .iter()
                        .map(|p| {
                            (
                                field(p, "name").unwrap_or_default().to_string(),
                                p.get("optional").and_then(Value::as_bool).unwrap_or(false),
                                p.get("repeating").and_then(Value::as_bool).unwrap_or(false),
                            )
                        })
                        .collect(),
                    takes: arr(f.get("params"))
                        .iter()
                        .map(|p| dax::Takes::from_word(field(p, "takes")))
                        .collect(),
                    description: (
                        field(f, "description").unwrap_or_default().to_string(),
                        field(f, "description_fr").unwrap_or_default().to_string(),
                    ),
                })
            })
            .collect();
        let keywords = arr(v.get("keywords"))
            .iter()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect();
        Functions { funcs, keywords }
    }

    /// These functions with the ones `doc` can call beside them first: its query's, the model's.
    fn with_user(&self, doc: &Doc, model: Option<&SemanticModel>) -> Cow<'_, Functions> {
        let mut funcs = functions::callable(doc, model);
        if funcs.is_empty() {
            return Cow::Borrowed(self);
        }
        funcs.extend(self.funcs.iter().cloned());
        Cow::Owned(Functions {
            funcs,
            keywords: self.keywords.clone(),
        })
    }

    fn get(&self, name: &str) -> Option<&dax::Func> {
        self.funcs.iter().find(|f| f.name.eq_ignore_ascii_case(name))
    }
}

/// One protocol diagnostic.
fn diagnostic(start: Pos, end: Pos, severity: &str, code: Option<&str>, message: &str) -> Value {
    let severity = match severity {
        "error" => 1,
        "warning" => 2,
        _ => 3,
    };
    let mut d = json!({
        "range": range(start, end.max(start)),
        "severity": severity,
        "source": "bicraft",
        "message": message,
    });
    if let (Some(code), Some(o)) = (code, d.as_object_mut()) {
        o.insert("code".into(), json!(code));
    }
    d
}

/// Whether DAX text is a query (its first word, after comments, is DEFINE or EVALUATE).
pub fn is_query(text: &str) -> bool {
    dax::lex(text)
        .iter()
        .find(|t| {
            t.class != dax::Class::Comment && text.get(t.range.clone()).is_some_and(|s| !s.trim().is_empty())
        })
        .and_then(|t| text.get(t.range.clone()))
        .is_some_and(|w| w.eq_ignore_ascii_case("DEFINE") || w.eq_ignore_ascii_case("EVALUATE"))
}

/// The kinds of TMDL object whose file `tmdl.check` reads as a script of its objects; a file
/// holding anything else (`model.tmdl`, `database.tmdl`) is checked for its syntax only.
const SCRIPTABLE: &[&str] = &[
    "table",
    "relationship",
    "expression",
    "role",
    "perspective",
    "cultureinfo",
    "function",
    "datasource",
];

/// A TMDL file as a script of its objects: `createOrReplace`, then every line one tab in.
fn as_script(text: &str) -> String {
    let mut out = String::with_capacity(text.len().saturating_add(text.len() / 16).saturating_add(32));
    out.push_str(bicraft_tmdl::CREATE_OR_REPLACE);
    out.push('\n');
    for l in text.split('\n') {
        out.push('\t');
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// The diagnostics of a document, `project` its model (when it has one).
pub fn diagnostics(doc: &Doc, s: &Session, project: Option<&Project>) -> Vec<Value> {
    let text = doc.text;
    let failed = |e: &str| {
        vec![diagnostic(
            Pos::default(),
            position::line_end(text, 0),
            "error",
            None,
            e,
        )]
    };
    match doc.lang {
        Lang::Dax => {
            if text.trim().is_empty() {
                return Vec::new();
            }
            let r = if is_query(text) {
                run(s, "dax.validate_query", json!({"query": text}))
            } else {
                run(s, "dax.validate", json!({"expression": text}))
            };
            match r {
                Ok(v) => arr(v.get("diagnostics"))
                    .iter()
                    .map(|d| {
                        let span = d.get("span");
                        let at = |k: &str| span.and_then(|s| num(s, k)).unwrap_or(0);
                        diagnostic(
                            position::position(text, at("start")),
                            position::position(text, at("end")),
                            text_or(d, "severity"),
                            field(d, "code"),
                            text_or(d, "message"),
                        )
                    })
                    .collect(),
                Err(e) => failed(&e),
            }
        }
        Lang::M => {
            if text.trim().is_empty() {
                return Vec::new();
            }
            m_diagnostics(s, text, |at| position::position(text, at)).unwrap_or_else(|e| failed(&e))
        }
        Lang::Tmdl => {
            let mut out = tmdl_diagnostics(doc, s, project);
            // the M of its partitions and shared expressions, at their places in the file
            for e in embedded::find(text, doc.file.unwrap_or("document.tmdl")) {
                if e.code == Code::M
                    && let Ok(ds) = m_diagnostics(s, &e.text, |at| e.file_pos(text, at))
                {
                    out.extend(ds);
                }
            }
            out
        }
        Lang::Bim => {
            if text.trim().is_empty() {
                return Vec::new();
            }
            bim::error_of(text)
                .map(|(at, message)| {
                    let end = position::line_end(text, at.line);
                    vec![diagnostic(at, end, "error", Some("tmsl"), &message)]
                })
                .unwrap_or_default()
        }
    }
}

fn text_or<'a>(v: &'a Value, k: &str) -> &'a str {
    field(v, k).unwrap_or_default()
}

/// `m.validate`'s diagnostics of `text`, `at` placing a byte of it in the document.
fn m_diagnostics(s: &Session, text: &str, at: impl Fn(usize) -> Pos) -> Result<Vec<Value>, String> {
    let v = run(s, "m.validate", json!({"expression": text}))?;
    Ok(arr(v.get("diagnostics"))
        .iter()
        .map(|d| {
            let (start, end) = m_span(text, d);
            diagnostic(
                at(start),
                at(end),
                text_or(d, "severity"),
                field(d, "code"),
                text_or(d, "message"),
            )
        })
        .collect())
}

/// The bytes an `m.validate` diagnostic covers: its byte span, else from its line and column
/// (characters, from 1) over its name, or to the line's end.
fn m_span(text: &str, d: &Value) -> (usize, usize) {
    if let Some(span) = d.get("span") {
        return (num(span, "start").unwrap_or(0), num(span, "end").unwrap_or(0));
    }
    let line = num(d, "line").unwrap_or(1).saturating_sub(1);
    let col = num(d, "column").unwrap_or(1).saturating_sub(1);
    let start = position::line_start(text, line);
    let l = position::line_text(text, line);
    let at = |chars: usize| start.saturating_add(position::byte_of_char(l, chars));
    let end = match d.get("name").and_then(Value::as_str) {
        Some(n) if !n.is_empty() => at(col.saturating_add(n.chars().count())),
        _ => start.saturating_add(l.len()),
    };
    (at(col), end)
}

/// A TMDL file's diagnostics: `tmdl.check` on the file as a script against the model (with every
/// open buffer in place), or its syntax alone for a file of the model's own settings. A file that
/// keeps the model from being read gets that error at its line.
fn tmdl_diagnostics(doc: &Doc, s: &Session, project: Option<&Project>) -> Vec<Value> {
    let text = doc.text;
    let file = doc.file.unwrap_or("document.tmdl");
    let at_line = |line: usize, msg: &str| {
        let l = line.saturating_sub(1);
        let lead = position::line_text(text, l)
            .chars()
            .take_while(|c| c.is_whitespace())
            .count();
        diagnostic(
            position::char_in_line(text, l, lead),
            position::line_end(text, l),
            "error",
            Some("tmdl-syntax"),
            msg,
        )
    };
    let parsed = match bicraft_tmdl::parse(file, text) {
        Ok(d) => d,
        Err(bicraft_tmdl::Error::Syntax { line, message, .. }) => return vec![at_line(line, &message)],
        Err(e) => return vec![at_line(1, &e.to_string())],
    };
    let scriptable = !parsed.roots.is_empty()
        && parsed.roots.iter().all(|&r| {
            parsed
                .node(r)
                .is_some_and(|n| !n.is_ref && SCRIPTABLE.contains(&n.kind.as_str()))
        });
    let mut out = Vec::new();
    if scriptable && s.model.is_some() {
        match run(s, "tmdl.check", json!({"script": as_script(text)})) {
            Ok(v) => {
                for p in arr(v.get("problems")) {
                    out.push(tmdl_problem(text, p));
                }
            }
            Err(e) => out.push(at_line(1, &e)),
        }
    }
    // the model read with this buffer in place failed at one of its lines
    if let Some(e) = project.and_then(|p| p.error.as_deref())
        && let Some(rest) = e.strip_prefix(file).and_then(|r| r.strip_prefix(':'))
        && out.is_empty()
    {
        let (line, msg) = rest
            .split_once(':')
            .and_then(|(l, m)| Some((l.trim().parse::<usize>().ok()?, m.trim())))
            .unwrap_or((1, rest));
        out.push(at_line(line, msg));
    }
    out
}

/// A `tmdl.check` problem of the file read as a script: its script line is one more than the
/// file's, its columns one more (the tab).
fn tmdl_problem(text: &str, p: &Value) -> Value {
    let to_file = |line: usize, col: usize| {
        let l = line.saturating_sub(2);
        let c = if line <= 1 { 0 } else { col.saturating_sub(2) };
        position::char_in_line(text, l, c)
    };
    let line = num(p, "line").unwrap_or(1);
    let start = to_file(line, num(p, "column").unwrap_or(1));
    let end = match (num(p, "end_line"), num(p, "end_column")) {
        (Some(l), Some(c)) => to_file(l, c),
        _ => start,
    };
    let end = if end <= start {
        position::line_end(text, start.line)
    } else {
        end
    };
    let message = text_or(p, "message");
    // a DAX diagnostic's `message [code]`: the code goes in its own field
    let split = message
        .strip_suffix(']')
        .and_then(|m| m.rsplit_once(" ["))
        .filter(|(_, c)| !c.is_empty() && !c.contains(' '));
    let (message, code) = match split {
        Some((m, c)) => (m, Some(c)),
        None => (message, None),
    };
    diagnostic(start, end, text_or(p, "severity"), code, message)
}

/// The piece of a document the DAX or M services read at a cursor: the whole text of a `.dax` or
/// `.m` file; in a TMDL file, the expression the cursor is in, else the cursor's line (read as
/// DAX).
struct Slice<'a> {
    code: Code,
    text: &'a str,
    spot: Spot<'a>,
    /// The table of a TMDL expression: the home table of its DAX, the table of an M partition
    /// (its columns in scope).
    table: Option<&'a str>,
}

/// Where a [`Slice`] is in its document.
enum Spot<'a> {
    Whole,
    Line(usize),
    Expression { e: &'a Embedded, file: &'a str },
}

/// The expressions of a TMDL document (none for other files).
fn expressions(doc: &Doc) -> Vec<Embedded> {
    match doc.lang {
        Lang::Tmdl => embedded::find(doc.text, doc.file.unwrap_or("document.tmdl")),
        _ => Vec::new(),
    }
}

impl<'a> Slice<'a> {
    /// The slice at `pos` and the cursor's byte in it.
    fn of(doc: &Doc<'a>, exprs: &'a [Embedded], pos: Pos) -> (Slice<'a>, usize) {
        let whole = |code| {
            (
                Slice {
                    code,
                    text: doc.text,
                    spot: Spot::Whole,
                    table: None,
                },
                position::offset(doc.text, pos),
            )
        };
        match doc.lang {
            // nothing is asked of a `model.bim` but its diagnostics
            Lang::Dax | Lang::Bim => whole(Code::Dax),
            Lang::M => whole(Code::M),
            Lang::Tmdl => {
                let inside = exprs.iter().find_map(|e| Some((e, e.offset_at(doc.text, pos)?)));
                if let Some((e, cur)) = inside {
                    let slice = Slice {
                        code: e.code,
                        text: &e.text,
                        spot: Spot::Expression { e, file: doc.text },
                        table: e.table.as_deref(),
                    };
                    return (slice, cur);
                }
                let t = position::line_text(doc.text, pos.line);
                let cur = position::offset(t, Pos { line: 0, ..pos });
                let slice = Slice {
                    code: Code::Dax,
                    text: t,
                    spot: Spot::Line(pos.line),
                    table: None,
                };
                (slice, cur)
            }
        }
    }

    /// The document position of byte `at` of the slice.
    fn pos(&self, at: usize) -> Pos {
        match self.spot {
            Spot::Whole => position::position(self.text, at),
            Spot::Line(line) => Pos {
                line,
                ..position::position(self.text, at)
            },
            Spot::Expression { e, file } => e.file_pos(file, at),
        }
    }

    /// The params of an M service at byte `cur`: the expression, the cursor (characters) and,
    /// with `scope` (`m.complete`, `m.hover`), the partition's table, whose columns are in scope.
    fn m_params(&self, cur: usize, scope: bool) -> Value {
        let mut p = json!({"expression": self.text, "cursor": position::char_of_byte(self.text, cur)});
        if let (true, Some(t), Some(o)) = (scope, self.table, p.as_object_mut()) {
            o.insert("table".into(), json!(t));
        }
        p
    }

    /// The document position of character `c` of the slice.
    fn pos_of_char(&self, c: usize) -> Pos {
        self.pos(position::byte_of_char(self.text, c))
    }
}

/// The model's tables with their columns and measures, for the DAX suggestions.
fn names(m: Option<&SemanticModel>) -> dax::Names {
    dax::Names {
        tables: m
            .map(|m| {
                m.tables
                    .iter()
                    .map(|t| {
                        (
                            t.name.clone(),
                            t.columns.iter().map(|c| c.name.clone()).collect(),
                            t.measures.iter().map(|x| x.name.clone()).collect(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// The completion items at `pos`; `home` is the table the cursor's TMDL line belongs to.
pub fn completion(doc: &Doc, s: &Session, funcs: &Functions, pos: Pos, home: Option<&str>) -> Vec<Value> {
    let exprs = expressions(doc);
    let (slice, cur) = Slice::of(doc, &exprs, pos);
    match slice.code {
        Code::M => {
            let mut params = slice.m_params(cur, true);
            if let Some(o) = params.as_object_mut() {
                o.insert("explicit".into(), json!(true));
            }
            let v = run(s, "m.complete", params);
            let Ok(v) = v else {
                return Vec::new();
            };
            let rep = v.get("replace");
            let at_char = |k: &str| slice.pos_of_char(rep.and_then(|r| num(r, k)).unwrap_or(0));
            let r = range(at_char("start"), at_char("end"));
            arr(v.get("items"))
                .iter()
                .map(|i| {
                    let kind = match text_or(i, "kind") {
                        "function" => 3,
                        "constant" => 21,
                        "keyword" => 14,
                        "step" => 6,
                        "query" => 9,
                        "column" => 5,
                        _ => 1,
                    };
                    json!({
                        "label": text_or(i, "label"),
                        "kind": kind,
                        "detail": text_or(i, "detail"),
                        "textEdit": {"range": r, "newText": text_or(i, "insert")},
                    })
                })
                .collect()
        }
        Code::Dax => {
            let funcs = &*funcs.with_user(doc, s.model.as_ref());
            let Some(ctx) = dax::context(slice.text, cur, true) else {
                return Vec::new();
            };
            let r = range(slice.pos(ctx.replace.start), slice.pos(ctx.replace.end));
            dax::suggestions(
                &ctx.want,
                &names(s.model.as_ref()),
                &funcs.funcs,
                &funcs.keywords,
                slice.table.or(home),
                false,
                dax::takes_at(slice.text, cur, &funcs.funcs),
            )
            .into_iter()
            .map(|x| {
                let (kind, detail) = match x.kind {
                    dax::Kind::Function => (
                        3,
                        funcs
                            .get(&x.label)
                            .map(|f| f.signature.clone())
                            .unwrap_or_default(),
                    ),
                    dax::Kind::Keyword => (14, "keyword".to_string()),
                    dax::Kind::Table => (7, "table".to_string()),
                    dax::Kind::Column => (5, "column".to_string()),
                    dax::Kind::Measure => (10, "measure".to_string()),
                };
                json!({
                    "label": x.label,
                    "kind": kind,
                    "detail": detail,
                    "textEdit": {"range": r, "newText": x.insert},
                })
            })
            .collect()
        }
    }
}

/// What the DAX name at a cursor names.
enum Target {
    Function(String),
    Table(String),
    /// `[Name]`, with the table written before it, if any.
    Member {
        table: Option<String>,
        name: String,
    },
}

/// The DAX token at byte `cur` of `text` and what it names.
fn target_at(
    text: &str,
    cur: usize,
    funcs: &Functions,
    model: Option<&SemanticModel>,
) -> Option<(Target, std::ops::Range<usize>)> {
    let toks = dax::lex(text);
    let k = toks
        .iter()
        .position(|t| t.range.start <= cur && cur < t.range.end && t.class != dax::Class::Plain)
        .or_else(|| {
            toks.iter()
                .position(|t| t.range.start <= cur && cur <= t.range.end && t.class != dax::Class::Plain)
        })
        .or_else(|| {
            toks.iter().position(|t| {
                t.range.start <= cur
                    && cur <= t.range.end
                    && text.get(t.range.clone()).is_some_and(|s| !s.trim().is_empty())
            })
        })?;
    let t = toks.get(k)?;
    let src = |r: &std::ops::Range<usize>| text.get(r.clone()).unwrap_or("");
    let word = src(&t.range);
    let target = match t.class {
        dax::Class::Function => Target::Function(word.to_string()),
        dax::Class::Column => {
            let name = word
                .strip_prefix('[')
                .map(|w| w.strip_suffix(']').unwrap_or(w))
                .unwrap_or(word)
                .replace("]]", "]");
            let table = k
                .checked_sub(1)
                .and_then(|p| toks.get(p))
                .filter(|p| p.range.end == t.range.start && p.class == dax::Class::Table)
                .map(|p| dax::unquote_table(src(&p.range)));
            Target::Member { table, name }
        }
        dax::Class::Table => Target::Table(dax::unquote_table(word)),
        dax::Class::Plain | dax::Class::Keyword => {
            let w = word.trim();
            let is_table = model.is_some_and(|m| m.tables.iter().any(|x| x.name.eq_ignore_ascii_case(w)));
            if is_table {
                Target::Table(w.to_string())
            } else if funcs.get(w).is_some() {
                Target::Function(w.to_string())
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some((target, t.range.clone()))
}

/// A `[Name]` resolved in the model: a measure (in its table, or anywhere), else a column of its
/// table or of the home table.
fn member<'m>(
    m: &'m SemanticModel,
    table: Option<&str>,
    name: &str,
    home: Option<&str>,
) -> Option<(Kind, &'m bicraft_model::Table)> {
    let named = |t: &&bicraft_model::Table, x: Option<&str>| x.is_none_or(|x| t.name.eq_ignore_ascii_case(x));
    if let Some(t) = m
        .tables
        .iter()
        .filter(|t| named(t, table))
        .find(|t| t.measures.iter().any(|x| x.name.eq_ignore_ascii_case(name)))
    {
        return Some((Kind::Measure, t));
    }
    let owner = table.or(home)?;
    m.tables
        .iter()
        .filter(|t| t.name.eq_ignore_ascii_case(owner))
        .find(|t| t.columns.iter().any(|c| c.name.eq_ignore_ascii_case(name)))
        .map(|t| (Kind::Column, t))
}

/// The hover at `pos`.
pub fn hover(doc: &Doc, s: &Session, funcs: &Functions, pos: Pos, home: Option<&str>) -> Option<Value> {
    let exprs = expressions(doc);
    let (slice, cur) = Slice::of(doc, &exprs, pos);
    if slice.code == Code::M {
        let v = run(s, "m.hover", slice.m_params(cur, true)).ok()?;
        let h = v.get("hover").filter(|h| h.is_object())?;
        let mut md = match field(h, "signature") {
            Some(sig) if !sig.is_empty() => format!("```\n{sig}\n```"),
            _ => format!("**{}** ({})", text_or(h, "name"), text_or(h, "kind")),
        };
        if let Some(d) = field(h, "description").filter(|d| !d.is_empty()) {
            md.push_str("\n\n");
            md.push_str(d);
        }
        let r = h.get("range");
        let at_char = |k: &str| slice.pos_of_char(r.and_then(|r| num(r, k)).unwrap_or(0));
        return Some(json!({
            "contents": {"kind": "markdown", "value": md},
            "range": range(at_char("start"), at_char("end")),
        }));
    }
    let model = s.model.as_ref();
    let funcs = &*funcs.with_user(doc, model);
    let (target, r) = target_at(slice.text, cur, funcs, model)?;
    let md = match target {
        Target::Function(name) => {
            let f = funcs.get(&name)?;
            let mut md = format!("```\n{}\n```", f.signature);
            if !f.description.0.is_empty() {
                md.push_str("\n\n");
                md.push_str(&f.description.0);
            }
            md
        }
        Target::Table(name) => {
            let t = model?
                .tables
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(&name))?;
            let mut md = format!(
                "**{}**: table, {} columns, {} measures",
                dax::quote_table(&t.name),
                t.columns.len(),
                t.measures.len()
            );
            if let Some(d) = t.description.as_deref().filter(|d| !d.is_empty()) {
                md.push_str("\n\n");
                md.push_str(d);
            }
            md
        }
        Target::Member { table, name } => {
            let m = model?;
            let (kind, t) = member(m, table.as_deref(), &name, slice.table.or(home))?;
            match kind {
                Kind::Measure => {
                    let x = t.measures.iter().find(|x| x.name.eq_ignore_ascii_case(&name))?;
                    let mut md = format!(
                        "**{}**: measure of {}",
                        dax::bracket(&x.name),
                        dax::quote_table(&t.name)
                    );
                    if let Some(f) = x.format_string.as_deref().filter(|f| !f.is_empty()) {
                        md.push_str(&format!(", format `{f}`"));
                    }
                    md.push_str(&format!("\n\n```dax\n{}\n```", x.expression.trim()));
                    if let Some(d) = x.description.as_deref().filter(|d| !d.is_empty()) {
                        md.push_str("\n\n");
                        md.push_str(d);
                    }
                    md
                }
                _ => {
                    let c = t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(&name))?;
                    let ty = serde_json::to_value(c.data_type)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_default();
                    let mut md = format!(
                        "**{}{}**: column, type `{ty}`",
                        dax::quote_table(&t.name),
                        dax::bracket(&c.name)
                    );
                    if let Some(e) = c.expression.as_deref() {
                        md.push_str(&format!("\n\n```dax\n{}\n```", e.trim()));
                    }
                    if let Some(d) = c.description.as_deref().filter(|d| !d.is_empty()) {
                        md.push_str("\n\n");
                        md.push_str(d);
                    }
                    md
                }
            }
        }
    };
    Some(json!({
        "contents": {"kind": "markdown", "value": md},
        "range": range(slice.pos(r.start), slice.pos(r.end)),
    }))
}

/// UTF-16 offsets of each parameter's name in a signature, found left to right (`None` for one
/// not found).
fn param_labels(signature: &str, names: &[String]) -> Vec<Value> {
    let mut from = signature.find('(').map_or(0, |i| i.saturating_add(1));
    names
        .iter()
        .map(|n| {
            let found = signature.get(from..).and_then(|rest| rest.find(n.as_str()));
            match found {
                Some(i) if !n.is_empty() => {
                    let start = from.saturating_add(i);
                    let end = start.saturating_add(n.len());
                    from = end;
                    let units = |b: usize| -> usize {
                        signature
                            .get(..b)
                            .map_or(0, |s| s.chars().map(char::len_utf16).sum())
                    };
                    json!({"label": [units(start), units(end)]})
                }
                _ => json!({"label": n}),
            }
        })
        .collect()
}

/// The signature help at `pos`.
pub fn signature_help(doc: &Doc, s: &Session, funcs: &Functions, pos: Pos) -> Option<Value> {
    let exprs = expressions(doc);
    let (slice, cur) = Slice::of(doc, &exprs, pos);
    let (signature, description, params, active) = if slice.code == Code::M {
        let v = run(s, "m.signature", slice.m_params(cur, false)).ok()?;
        let f = v.get("function").filter(|f| f.is_object())?;
        let names: Vec<String> = arr(f.get("params"))
            .iter()
            .map(|p| text_or(p, "name").to_string())
            .collect();
        (
            text_or(f, "signature").to_string(),
            text_or(f, "description").to_string(),
            names,
            num(&v, "active"),
        )
    } else {
        let (name, arg) = dax::call_at(slice.text, cur)?;
        let funcs = &*funcs.with_user(doc, s.model.as_ref());
        let f = funcs.get(&name)?;
        (
            f.signature.clone(),
            f.description.0.clone(),
            f.params.iter().map(|p| p.0.clone()).collect(),
            dax::param_index(f, arg),
        )
    };
    let mut sig = json!({
        "label": signature,
        "documentation": description,
        "parameters": param_labels(&signature, &params),
    });
    if let (Some(a), Some(o)) = (active, sig.as_object_mut()) {
        o.insert("activeParameter".into(), json!(a));
    }
    Some(json!({"signatures": [sig], "activeSignature": 0, "activeParameter": active}))
}

/// Where the DAX name at `pos` is declared, as `(file relative to definition/, place)`.
pub fn definition<'p>(
    doc: &Doc,
    project: &'p Project,
    funcs: &Functions,
    pos: Pos,
    home: Option<&str>,
) -> Option<&'p Place> {
    let exprs = expressions(doc);
    let (slice, cur) = Slice::of(doc, &exprs, pos);
    if slice.code == Code::M {
        return None;
    }
    let model = project.session.model.as_ref();
    let funcs = &*funcs.with_user(doc, model);
    let (target, _) = target_at(slice.text, cur, funcs, model)?;
    match target {
        Target::Function(name) => project.find(Kind::Function, None, &name),
        Target::Table(name) => project.find(Kind::Table, None, &name),
        Target::Member { table, name } => {
            let (kind, t) = member(model?, table.as_deref(), &name, slice.table.or(home))?;
            project.find(kind, Some(&t.name), &name)
        }
    }
}

/// The function a `.dax` query defines that the cursor names, at a call or its declaration.
pub fn query_function_at(doc: &Doc, pos: Pos) -> Option<String> {
    if doc.lang != Lang::Dax {
        return None;
    }
    let at = position::offset(doc.text, pos);
    // the cursor stands in the name or just after it
    let before = || doc.text.get(..at)?.char_indices().next_back().map(|(i, _)| i);
    let (_, name) = dax::function_at(doc.text, at).or_else(|| dax::function_at(doc.text, before()?))?;
    (!functions::declared_in_query(doc.text, name).is_empty()).then(|| name.to_string())
}

/// What the cursor names in the model.
pub enum Named {
    Object(ObjectRef),
    /// A user-defined function.
    Function(String),
}

/// The table, column, measure or user-defined function of the model the cursor names: a name in
/// DAX, or, in a TMDL file, the declaration on the cursor's line. Named as the model names it.
pub fn object_at(
    doc: &Doc,
    project: &Project,
    funcs: &Functions,
    pos: Pos,
    home: Option<&str>,
) -> Option<Named> {
    let model = project.session.model.as_ref()?;
    let funcs = &*funcs.with_user(doc, Some(model));
    let exprs = expressions(doc);
    let (slice, cur) = Slice::of(doc, &exprs, pos);
    let function = |name: &str| bicraft_dax::udf::model_function(model, name).map(|f| Named::Function(f.0));
    let named = if slice.code == Code::Dax {
        target_at(slice.text, cur, funcs, Some(model)).and_then(|(target, _)| match target {
            Target::Function(name) => function(&name),
            Target::Table(name) => model
                .tables
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(&name))
                .map(|t| Named::Object(ObjectRef::Table { name: t.name.clone() })),
            Target::Member { table, name } => {
                let (kind, t) = member(model, table.as_deref(), &name, slice.table.or(home))?;
                member_ref(kind, t, &name).map(Named::Object)
            }
        })
    } else {
        None
    };
    named.or_else(|| {
        // a declaration's line in a TMDL file
        let file = doc.file?;
        let line = pos.line.saturating_add(1);
        let p = project.places.iter().find(|p| p.file == file && p.line == line)?;
        if p.kind == Kind::Function {
            return function(&p.name);
        }
        let t = model
            .tables
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(&p.table))?;
        match p.kind {
            Kind::Table => Some(ObjectRef::Table { name: t.name.clone() }),
            kind => member_ref(kind, t, &p.name),
        }
        .map(Named::Object)
    })
}

/// A column or measure of `t` as a reference, named as the model names it.
fn member_ref(kind: Kind, t: &bicraft_model::Table, name: &str) -> Option<ObjectRef> {
    let table = t.name.clone();
    match kind {
        Kind::Measure => t
            .measures
            .iter()
            .find(|x| x.name.eq_ignore_ascii_case(name))
            .map(|x| ObjectRef::Measure {
                table,
                name: x.name.clone(),
            }),
        Kind::Column => t
            .columns
            .iter()
            .find(|x| x.name.eq_ignore_ascii_case(name))
            .map(|x| ObjectRef::Column {
                table,
                name: x.name.clone(),
            }),
        Kind::Table | Kind::Function => None,
    }
}

/// `text` laid out by `dax.format` or `m.format`.
fn formatted(s: &Session, code: Code, text: &str) -> Result<String, String> {
    let (id, params, key) = match code {
        Code::Dax => ("dax.format", json!({"query": text}), "query"),
        Code::M => ("m.format", json!({"expression": text}), "expression"),
    };
    let v = run(s, id, params)?;
    Ok(field(&v, key).unwrap_or(text).to_string())
}

/// A TMDL file laid out as BIcraft's writer lays a model out, its DAX and M by `dax.format` and
/// `m.format` (an expression they cannot read stays as written, as does a user-defined function).
fn formatted_tmdl(s: &Session, text: &str, file: &str) -> Result<String, String> {
    let code: HashMap<usize, Code> = embedded::find(text, file)
        .iter()
        .filter(|e| !e.udf)
        .map(|e| (e.line, e.code))
        .collect();
    bicraft_tmdl::format_document(file, text, &mut |line, expression| {
        let new = formatted(s, *code.get(&line)?, expression).ok()?;
        (!new.trim().is_empty()).then_some(new)
    })
    .map_err(|e| e.to_string())
}

/// The edits that format the document: `dax.format` for DAX, `m.format` for M, BIcraft's TMDL
/// layout for TMDL; an error when it cannot be formatted as it stands.
pub fn formatting(doc: &Doc, s: &Session) -> Result<Vec<Value>, String> {
    if doc.text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let new = match doc.lang {
        Lang::Dax => formatted(s, Code::Dax, doc.text)?,
        Lang::M => formatted(s, Code::M, doc.text)?,
        Lang::Tmdl => formatted_tmdl(s, doc.text, doc.file.unwrap_or("document.tmdl"))?,
        Lang::Bim => return Ok(Vec::new()),
    };
    if new == doc.text {
        return Ok(Vec::new());
    }
    let end = position::position(doc.text, doc.text.len());
    Ok(vec![json!({"range": range(Pos::default(), end), "newText": new})])
}
