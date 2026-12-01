//! Token-level scans of M text that need no evaluation: the members of a section document
//! (`section Section1; shared Query1 = …;`, the form of a Power Query template's
//! `MashupDocument.pq`, a Dataflow's `mashup.pq` and a CDM `model.json`'s `pbi:mashup`
//! document), and the text literals of an expression with the call or record field they sit in
//! (`file.redact`). Both follow the lexical grammar of the M specification (Microsoft Learn,
//! "Power Query M language specification", *Lexical structure* and *Sections*).

use super::lexer::{Tok, tokenize};
use crate::{Error, Limits};

/// A member of a section document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionMember {
    pub name: String,
    /// The member's expression, as written (between `=` and the closing `;`).
    pub expression: String,
    pub shared: bool,
}

/// A section document's name and members. Text that is not a section document (no leading
/// `section` keyword) is an error. Nesting (brackets, braces, parentheses) is capped by
/// `limits.max_depth`.
pub fn section_members(src: &str, limits: &Limits) -> Result<(String, Vec<SectionMember>), Error> {
    if src.len() > limits.max_bytes {
        return Err(Error::LimitExceeded(format!(
            "the M document is {} bytes (limit {})",
            src.len(),
            limits.max_bytes
        )));
    }
    let toks = tokenize(src, limits)?;
    let bad = |line: usize, column: usize, m: &str| Error::Syntax {
        format: "M",
        line,
        column,
        message: m.to_string(),
    };
    let mut i = 0usize;
    // optional section attributes `[ … ]` before `section` are skipped with the members'
    // bracket counting below
    let at = |i: usize| toks.get(i);
    let Some(first) = at(i) else {
        return Err(bad(1, 1, "empty document"));
    };
    if !matches!(&first.tok, Tok::Ident(s) if s == "section") {
        return Err(bad(first.line, first.column, "expected `section`"));
    }
    i += 1;
    let name = match at(i).map(|t| &t.tok) {
        Some(Tok::Ident(s) | Tok::Quoted(s)) => {
            i += 1;
            s.clone()
        }
        _ => String::new(),
    };
    match at(i) {
        Some(t) if t.tok == Tok::Punct(";") => i += 1,
        Some(t) => return Err(bad(t.line, t.column, "expected `;` after the section name")),
        None => return Err(bad(1, 1, "unexpected end")),
    }
    let mut members = Vec::new();
    while let Some(t) = at(i) {
        if t.tok == Tok::Eof {
            break;
        }
        // member attributes `[ … ]` are skipped
        if t.tok == Tok::Punct("[") {
            i = skip_group(&toks, i, limits)?;
            continue;
        }
        let shared = matches!(&t.tok, Tok::Ident(s) if s == "shared");
        if shared {
            i += 1;
        }
        let Some(nt) = at(i) else { break };
        let name = match &nt.tok {
            Tok::Ident(s) | Tok::Quoted(s) => s.clone(),
            _ => return Err(bad(nt.line, nt.column, "expected a member name")),
        };
        i += 1;
        match at(i) {
            Some(t) if t.tok == Tok::Punct("=") => i += 1,
            Some(t) => return Err(bad(t.line, t.column, "expected `=` after the member name")),
            None => return Err(bad(nt.line, nt.column, "unexpected end")),
        }
        let start = at(i).map_or(src.len(), |t| t.start);
        let mut depth = 0usize;
        let end = loop {
            let Some(t) = at(i) else {
                return Err(bad(nt.line, nt.column, "member without a closing `;`"));
            };
            match &t.tok {
                Tok::Eof => return Err(bad(t.line, t.column, "member without a closing `;`")),
                Tok::Punct("(" | "[" | "{") => {
                    depth += 1;
                    if depth > limits.max_depth {
                        return Err(Error::LimitExceeded(format!(
                            "M nesting deeper than {}",
                            limits.max_depth
                        )));
                    }
                }
                Tok::Punct(")" | "]" | "}") => depth = depth.saturating_sub(1),
                Tok::Punct(";") if depth == 0 => break t.start,
                _ => {}
            }
            i += 1;
        };
        i += 1;
        let expression = src.get(start..end).unwrap_or_default().trim().to_string();
        members.push(SectionMember {
            name,
            expression,
            shared,
        });
    }
    Ok((name, members))
}

/// The index after the group opened at `i` (`[`, `(` or `{`).
fn skip_group(toks: &[super::lexer::Token], mut i: usize, limits: &Limits) -> Result<usize, Error> {
    let mut depth = 0usize;
    while let Some(t) = toks.get(i) {
        match &t.tok {
            Tok::Punct("(" | "[" | "{") => {
                depth += 1;
                if depth > limits.max_depth {
                    return Err(Error::LimitExceeded(format!(
                        "M nesting deeper than {}",
                        limits.max_depth
                    )));
                }
            }
            Tok::Punct(")" | "]" | "}") => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Ok(i + 1);
                }
            }
            Tok::Eof => break,
            _ => {}
        }
        i += 1;
    }
    Ok(i)
}

/// A text literal of an M expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextLiteral {
    /// The literal's value (escapes resolved).
    pub value: String,
    /// When the literal is a whole argument of a call: the function's name and the argument's
    /// position (`Sql.Database("srv", "db")`: `("Sql.Database", 0)` and `(…, 1)`).
    pub call: Option<(String, usize)>,
    /// When the literal is the value of a record field (`[Password = "…"]`): the field name.
    pub field: Option<String>,
    /// Byte range of the literal in the source, quotes included.
    pub span: (usize, usize),
    /// When the literal is a field value of the record of an item access
    /// (`Source{[Schema = "dbo", Item = "Sales"]}`): an id the literals of that record share.
    pub selector: Option<usize>,
}

/// An identifier passed as a whole argument of a call (`Sql.Database(ServerName, …)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentArgument {
    pub name: String,
    pub call: String,
    pub position: usize,
}

/// The text literals of `src` and the identifiers passed as whole call arguments.
pub fn text_literals(src: &str, limits: &Limits) -> Result<(Vec<TextLiteral>, Vec<IdentArgument>), Error> {
    if src.len() > limits.max_bytes {
        return Err(Error::LimitExceeded(format!(
            "the M text is {} bytes (limit {})",
            src.len(),
            limits.max_bytes
        )));
    }
    let toks = tokenize(src, limits)?;
    // the open groups: the call's name for a call's parentheses, and its current argument
    struct Frame {
        call: Option<String>,
        arg: usize,
        record: bool,
        /// `{` of an item access (`x{…}`), not a list.
        item_access: bool,
        /// The record of an item access: its id.
        selector: Option<usize>,
    }
    let mut stack: Vec<Frame> = Vec::new();
    let mut selectors = 0usize;
    let mut lits = Vec::new();
    let mut idents = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        let prev = i.checked_sub(1).and_then(|j| toks.get(j)).map(|t| &t.tok);
        let next = toks.get(i + 1).map(|t| &t.tok);
        match &t.tok {
            Tok::Punct(p @ ("(" | "[" | "{")) => {
                if stack.len() >= limits.max_depth {
                    return Err(Error::LimitExceeded(format!(
                        "M nesting deeper than {}",
                        limits.max_depth
                    )));
                }
                let call = match (p, prev) {
                    (&"(", Some(Tok::Ident(name) | Tok::Quoted(name))) if !is_keyword(name) => {
                        Some(name.clone())
                    }
                    _ => None,
                };
                let item_access = *p == "{" && matches!(prev, Some(Tok::Ident(n)) if !is_keyword(n))
                    || *p == "{" && matches!(prev, Some(Tok::Quoted(_) | Tok::Punct(")" | "]" | "}")));
                let selector = (*p == "["
                    && matches!(prev, Some(Tok::Punct("{")))
                    && stack.last().is_some_and(|f| f.item_access))
                .then(|| {
                    selectors += 1;
                    selectors
                });
                stack.push(Frame {
                    call,
                    arg: 0,
                    record: *p == "[",
                    item_access,
                    selector,
                });
            }
            Tok::Punct(")" | "]" | "}") => {
                stack.pop();
            }
            Tok::Punct(",") => {
                if let Some(f) = stack.last_mut() {
                    f.arg = f.arg.saturating_add(1);
                }
            }
            Tok::Text(value) | Tok::Ident(value) | Tok::Quoted(value) => {
                let whole = matches!(prev, Some(Tok::Punct("(" | ",")))
                    && matches!(next, Some(Tok::Punct(")" | ",")));
                let in_call = stack
                    .last()
                    .and_then(|f| f.call.as_ref().map(|c| (c.clone(), f.arg)))
                    .filter(|_| whole);
                if let Tok::Text(_) = &t.tok {
                    let field = match (prev, i.checked_sub(2).and_then(|j| toks.get(j)).map(|t| &t.tok)) {
                        (Some(Tok::Punct("=")), Some(Tok::Ident(n) | Tok::Quoted(n)))
                            if stack.last().is_some_and(|f| f.record) =>
                        {
                            Some(n.clone())
                        }
                        _ => None,
                    };
                    let selector = stack.last().and_then(|f| f.selector).filter(|_| field.is_some());
                    lits.push(TextLiteral {
                        value: value.clone(),
                        call: in_call,
                        field,
                        span: (t.start, t.end),
                        selector,
                    });
                } else if let Some((call, position)) = in_call
                    && !is_keyword(value)
                {
                    idents.push(IdentArgument {
                        name: value.clone(),
                        call,
                        position,
                    });
                }
            }
            _ => {}
        }
    }
    Ok((lits, idents))
}

/// `src` with its literal data rewritten (`file.redact {data}`), or `None` when nothing changed:
/// the texts of the rows of Desktop's Enter data (`Table.FromRows(Json.Document(
/// Binary.Decompress(Binary.FromText("…", BinaryEncoding.Base64), Compression.Deflate)))`, the
/// rows inflated, each JSON text passed to `f`, deflated and encoded again; module docs of
/// [`super::entered`]) and the text literals of a `#table` literal's rows argument. `f` returns
/// the new text, or `None` to keep a value. A compressed block that does not read as rows is an
/// error, so no data is left in place unseen.
pub fn map_literal_data(
    src: &str,
    limits: &Limits,
    f: &mut dyn FnMut(&str) -> Option<String>,
) -> Result<Option<String>, Error> {
    if src.len() > limits.max_bytes {
        return Err(Error::LimitExceeded(format!(
            "the M text is {} bytes (limit {})",
            src.len(),
            limits.max_bytes
        )));
    }
    let toks = tokenize(src, limits)?;
    struct Frame {
        call: Option<String>,
        arg: usize,
    }
    let mut stack: Vec<Frame> = Vec::new();
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        let prev = i.checked_sub(1).and_then(|j| toks.get(j)).map(|t| &t.tok);
        let next = toks.get(i + 1).map(|t| &t.tok);
        match &t.tok {
            Tok::Punct(p @ ("(" | "[" | "{")) => {
                if stack.len() >= limits.max_depth {
                    return Err(Error::LimitExceeded(format!(
                        "M nesting deeper than {}",
                        limits.max_depth
                    )));
                }
                let call = match (p, prev) {
                    (&"(", Some(Tok::Ident(name) | Tok::Hash(name))) if !is_keyword(name) => {
                        Some(name.clone())
                    }
                    _ => None,
                };
                stack.push(Frame { call, arg: 0 });
            }
            Tok::Punct(")" | "]" | "}") => {
                stack.pop();
            }
            Tok::Punct(",") => {
                if let Some(f) = stack.last_mut() {
                    f.arg = f.arg.saturating_add(1);
                }
            }
            Tok::Text(value) => {
                let in_rows = stack
                    .iter()
                    .any(|f| f.call.as_deref() == Some("#table") && f.arg == 1);
                let packed = stack
                    .last()
                    .is_some_and(|f| f.call.as_deref() == Some("Binary.FromText") && f.arg == 0)
                    && matches!(prev, Some(Tok::Punct("(")))
                    && matches!(next, Some(Tok::Punct(")" | ",")))
                    && stack
                        .iter()
                        .any(|f| f.call.as_deref() == Some("Binary.Decompress"));
                if packed {
                    if let Some(b64) = map_packed_rows(value, limits, f)? {
                        edits.push((t.start, t.end, format!("\"{b64}\"")));
                    }
                } else if in_rows && let Some(new) = f(value) {
                    edits.push((t.start, t.end, super::entered::m_literal(&new)));
                }
            }
            _ => {}
        }
    }
    if edits.is_empty() {
        return Ok(None);
    }
    let mut out = String::with_capacity(src.len());
    let mut at = 0usize;
    for (start, end, new) in edits {
        out.push_str(src.get(at..start).unwrap_or_default());
        out.push_str(&new);
        at = end;
    }
    out.push_str(src.get(at..).unwrap_or_default());
    Ok(Some(out))
}

/// An Enter data block (base64 of raw DEFLATE of JSON rows) with its texts mapped by `f`;
/// `None` when no text changed.
fn map_packed_rows(
    b64: &str,
    limits: &Limits,
    f: &mut dyn FnMut(&str) -> Option<String>,
) -> Result<Option<String>, Error> {
    let bad = |why: &str| Error::InvalidTable(format!("an Enter data block {why}"));
    let packed = super::lib::misc::base64_decode(b64).ok_or_else(|| bad("is not base64"))?;
    let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, limits.max_bytes)
        .map_err(|_| bad("does not inflate (or is too large)"))?;
    let mut rows: serde_json::Value =
        serde_json::from_slice(&raw).map_err(|_| bad("does not hold JSON rows"))?;
    let mut changed = false;
    let mut stack = vec![&mut rows];
    while let Some(v) = stack.pop() {
        match v {
            serde_json::Value::String(s) => {
                if let Some(new) = f(s) {
                    changed |= new != *s;
                    *s = new;
                }
            }
            serde_json::Value::Array(a) => stack.extend(a.iter_mut().rev()),
            serde_json::Value::Object(o) => stack.extend(o.values_mut()),
            _ => {}
        }
    }
    if !changed {
        return Ok(None);
    }
    let json = serde_json::to_string(&rows).map_err(|_| bad("cannot be written again"))?;
    let packed = miniz_oxide::deflate::compress_to_vec(json.as_bytes(), 9);
    Ok(Some(super::lib::misc::base64_encode(&packed)))
}

fn is_keyword(s: &str) -> bool {
    matches!(
        s,
        "and"
            | "as"
            | "each"
            | "else"
            | "error"
            | "false"
            | "if"
            | "in"
            | "is"
            | "let"
            | "meta"
            | "not"
            | "null"
            | "or"
            | "otherwise"
            | "section"
            | "shared"
            | "then"
            | "true"
            | "try"
            | "type"
    )
}
