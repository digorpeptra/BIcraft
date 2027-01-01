//! DAX user-defined functions as text: their doc comment (`///` lines with `@param` and
//! `@returns` tags, as the "DAX user-defined functions" page of the DAX reference writes them),
//! their signature read from `( parameters ) => body`, the ones a query's `DEFINE FUNCTION`
//! declares, and the function name under a position, for the signature help and the hover.
//! Role: describe dax-expression (ui)

use std::ops::Range;

use crate::{Class, Func, Tok, lex};

/// Most parameters read (the reference's limit).
const MAX_PARAMS: usize = 256;
/// Most functions read from one query.
const MAX_FUNCTIONS: usize = 1000;
/// Longest line looked at for the name under the pointer.
const MAX_LINE: usize = 64 * 1024;

/// A function's doc comment, without its `///`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Doc {
    /// The text before the first tag.
    pub summary: String,
    /// (parameter, its text) of each `@param`.
    pub params: Vec<(String, String)>,
    /// The text of `@returns`.
    pub returns: String,
}

/// The parameter a `@param` line's text names: (its bytes in `rest`, what follows it). The type
/// in braces before it and the brackets of an optional one are left out.
fn doc_param(rest: &str) -> Option<(Range<usize>, &str)> {
    let mut at = rest.len() - rest.trim_start().len();
    if rest.get(at..)?.starts_with('{') {
        at += rest.get(at..)?.find('}')? + 1;
        at += rest.get(at..)?.len() - rest.get(at..)?.trim_start().len();
    }
    if rest.get(at..)?.starts_with('[') {
        at += 1;
    }
    let tail = rest.get(at..)?;
    let len = tail
        .char_indices()
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
        .map_or(tail.len(), |(i, _)| i);
    (len > 0).then(|| (at..at + len, tail.get(len..).unwrap_or("")))
}

/// Reads a doc comment (the lines of a function's description).
pub fn parse_doc(text: &str) -> Doc {
    enum At {
        Summary,
        Param,
        Returns,
        Other,
    }
    fn join(into: &mut String, line: &str) {
        if !into.is_empty() && !line.is_empty() {
            into.push(' ');
        }
        into.push_str(line);
    }
    let mut doc = Doc::default();
    let mut at = At::Summary;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("@param") {
            at = At::Other;
            if let Some((name, after)) = doc_param(rest) {
                let after = after.trim_start_matches(']').trim();
                let after = after.strip_prefix('-').unwrap_or(after).trim();
                let name = rest.get(name).unwrap_or("").to_string();
                doc.params.push((name, after.to_string()));
                at = At::Param;
            }
        } else if let Some(rest) = line
            .strip_prefix("@returns")
            .or_else(|| line.strip_prefix("@return"))
        {
            let rest = rest.trim();
            // `@returns {TYPE} text`
            let rest = match rest.strip_prefix('{').and_then(|r| r.split_once('}')) {
                Some((_, r)) => r.trim(),
                None => rest,
            };
            doc.returns = rest.to_string();
            at = At::Returns;
        } else if line.starts_with('@') {
            at = At::Other;
        } else {
            match at {
                At::Summary => join(&mut doc.summary, line),
                At::Param => {
                    if let Some((_, t)) = doc.params.last_mut() {
                        join(t, line);
                    }
                }
                At::Returns => join(&mut doc.returns, line),
                At::Other => {}
            }
        }
    }
    doc
}

/// `text` (a doc comment) with the parameter `old` of its `@param` tags named `new`; `None` when
/// no tag names it.
pub fn rename_doc_param(text: &str, old: &str, new: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len() + new.len());
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let tag = line.len() - line.trim_start().len();
        let named = line
            .get(tag..)
            .and_then(|l| l.strip_prefix("@param"))
            .and_then(|rest| Some((line.len() - rest.len(), doc_param(rest)?.0)))
            .map(|(from, r)| from + r.start..from + r.end)
            .filter(|r| line.get(r.clone()).is_some_and(|n| n.eq_ignore_ascii_case(old)));
        match named {
            Some(r) => {
                out.push_str(line.get(..r.start).unwrap_or(""));
                out.push_str(new);
                out.push_str(line.get(r.end..).unwrap_or(""));
                changed = true;
            }
            None => out.push_str(line),
        }
    }
    changed.then_some(out)
}

/// The doc comment above byte `at` of a query: the run of `///` lines that ends on the line
/// before it, without their marks (empty without one).
pub fn doc_above(text: &str, at: usize) -> String {
    let mut lines: Vec<&str> = Vec::new();
    let head = text.get(..at).unwrap_or("");
    let head = head.rsplit_once('\n').map_or("", |(h, _)| h);
    for l in head.rsplit('\n') {
        match l.trim().strip_prefix("///") {
            Some(l) => lines.push(l.strip_prefix(' ').unwrap_or(l)),
            None => break,
        }
    }
    lines.reverse();
    lines.join("\n")
}

/// A user-defined function for the signature help, the hover and the completion, from its
/// definition `( parameters ) => body` and its doc comment.
pub fn user_function(name: &str, definition: &str, doc: &str) -> Func {
    // only the parameters are read, however long the body is
    let toks = lex(definition.get(..params_end(definition)).unwrap_or(""));
    let src = |r: Range<usize>| definition.get(r).unwrap_or("");
    let mut params: Vec<(String, bool, bool)> = Vec::new();
    let mut texts: Vec<String> = Vec::new();
    let mut depth = 0usize;
    let mut part: Vec<&Tok> = Vec::new();
    for t in &toks {
        let op = if t.class == Class::Operator {
            src(t.range.clone())
        } else {
            ""
        };
        let ends = (op == "," && depth == 1) || (op == ")" && depth == 1);
        if ends {
            if let (Some(first), Some(last)) = (part.first(), part.last())
                && params.len() < MAX_PARAMS
            {
                let optional = part
                    .iter()
                    .any(|p| p.class == Class::Operator && src(p.range.clone()) == "=");
                params.push((src(first.range.clone()).to_string(), optional, false));
                let written: Vec<&str> = src(first.range.start..last.range.end)
                    .split_whitespace()
                    .collect();
                texts.push(written.join(" "));
            }
            part.clear();
        } else if depth > 0 {
            part.push(t);
        }
        match op {
            "(" | "{" => depth += 1,
            ")" | "}" => depth = depth.saturating_sub(1),
            _ => {}
        }
        if ends && op == ")" {
            break;
        }
    }
    let mut signature = format!("{name}(");
    for (i, ((_, optional, _), text)) in params.iter().zip(&texts).enumerate() {
        let sep = if i == 0 { "" } else { ", " };
        if *optional {
            signature.push_str(&format!("[{sep}{text}]"));
        } else {
            signature.push_str(&format!("{sep}{text}"));
        }
    }
    signature.push(')');
    let doc = parse_doc(doc);
    let describe = |returns: &str| {
        let mut lines = Vec::new();
        if !doc.summary.is_empty() {
            lines.push(doc.summary.clone());
        }
        lines.extend(
            doc.params
                .iter()
                .filter(|p| !p.1.is_empty())
                .map(|(n, t)| format!("{n}: {t}")),
        );
        if !doc.returns.is_empty() {
            lines.push(format!("{returns}{}", doc.returns));
        }
        lines.join("\n")
    };
    Func {
        name: name.to_string(),
        signature,
        // `c: ColumnRef`
        takes: texts
            .iter()
            .map(|t| match t.to_ascii_lowercase().contains("columnref") {
                true => crate::Takes::Column,
                false => crate::Takes::Any,
            })
            .collect(),
        params,
        description: (describe("Returns: "), describe("Renvoie : ")),
    }
}

/// Where the parameter list of a definition ends, past its `)` (the text's end without one).
fn params_end(definition: &str) -> usize {
    definition.find("=>").unwrap_or(definition.len().min(MAX_LINE))
}

/// What a doc comment says of parameter `name` in a [`user_function`]'s description.
pub fn param_doc<'a>(description: &'a str, name: &str) -> Option<&'a str> {
    description.lines().find_map(|l| {
        let (n, t) = l.split_once(": ")?;
        n.eq_ignore_ascii_case(name).then_some(t)
    })
}

/// The functions a query's `DEFINE FUNCTION`s declare, with the doc comments above them.
pub fn defined_functions(text: &str) -> Vec<Func> {
    let toks = lex(text);
    let src = |t: &Tok| text.get(t.range.clone()).unwrap_or("");
    let mut out = Vec::new();
    for w in toks.windows(4) {
        let [function, name, equals, open] = w else {
            continue;
        };
        if out.len() >= MAX_FUNCTIONS {
            break;
        }
        if !src(function).eq_ignore_ascii_case("FUNCTION")
            || !matches!(name.class, Class::Plain | Class::Keyword)
            || src(equals) != "="
            || src(open) != "("
        {
            continue;
        }
        let definition = text.get(open.range.start..).unwrap_or("");
        let doc = doc_above(text, function.range.start);
        out.push(user_function(src(name), definition, &doc));
    }
    out
}

/// The name of the function called (or declared after `FUNCTION`) at byte `at` of `text`, and its
/// bytes; read from its line alone.
pub fn function_at(text: &str, at: usize) -> Option<(Range<usize>, &str)> {
    let start = text.get(..at)?.rfind('\n').map_or(0, |i| i + 1);
    let end = text.get(at..)?.find('\n').map_or(text.len(), |i| at + i);
    let line = text.get(start..end).filter(|l| l.len() <= MAX_LINE)?;
    let toks = lex(line);
    let i = toks
        .iter()
        .position(|t| t.range.start + start <= at && at < t.range.end + start)?;
    let t = toks.get(i)?;
    let declared = || {
        i.checked_sub(1)
            .and_then(|p| toks.get(p))
            .and_then(|p| line.get(p.range.clone()))
            .is_some_and(|p| p.eq_ignore_ascii_case("FUNCTION"))
    };
    if t.class != Class::Function && !(t.class == Class::Plain && declared()) {
        return None;
    }
    let r = t.range.start + start..t.range.end + start;
    Some((r.clone(), text.get(r)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUERY: &str = "DEFINE\n    // not a doc\n    /// Adds the tax\n    /// to an amount\n    /// @param {NUMERIC} amount - before tax\n    /// @param {NUMERIC} [rate] - its rate\n    /// @returns the total\n    FUNCTION Tax.Add = ( amount : NUMERIC,\n        rate : NUMERIC = MAX(0.1, 0) ) => amount * (1 + rate)\n\n    FUNCTION Plain = () => 1\nEVALUATE { Tax.Add(1) }";

    /// A query's functions come with their parameters and what the doc comment above them says.
    #[test]
    fn a_defined_function_reads_its_signature_and_doc_comment() {
        let f = defined_functions(QUERY);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].name, "Tax.Add");
        assert_eq!(
            f[0].signature,
            "Tax.Add(amount : NUMERIC[, rate : NUMERIC = MAX(0.1, 0)])"
        );
        assert_eq!(
            f[0].params,
            [
                ("amount".to_string(), false, false),
                ("rate".to_string(), true, false)
            ]
        );
        let d = &f[0].description.0;
        assert!(d.starts_with("Adds the tax to an amount\n"), "{d}");
        assert_eq!(param_doc(d, "RATE"), Some("its rate"));
        assert!(d.ends_with("the total"), "{d}");
        assert_eq!((f[1].params.len(), f[1].description.0.as_str()), (0, ""));
    }

    #[test]
    fn a_doc_comment_follows_a_renamed_parameter_only_in_its_tag() {
        let doc = "rate of a rate\n  @param {NUMERIC} [rate] - the rate\n@param rates - more";
        assert_eq!(
            rename_doc_param(doc, "Rate", "share").as_deref(),
            Some("rate of a rate\n  @param {NUMERIC} [share] - the rate\n@param rates - more")
        );
        assert_eq!(rename_doc_param(doc, "amount", "x"), None);
    }

    #[test]
    fn the_function_under_a_position_is_a_call_or_a_declaration() {
        let at = |needle: &str| function_at(QUERY, QUERY.rfind(needle).unwrap() + 1).map(|x| x.1);
        assert_eq!(at("Tax.Add(1"), Some("Tax.Add"));
        assert_eq!(at("Plain"), Some("Plain"));
        assert_eq!(at("EVALUATE"), None);
    }

    /// Any text at any position: an answer, never a panic.
    #[test]
    fn hostile_text_is_read() {
        let broken = [
            "FUNCTION é = (é : {",
            "@param {",
            "@param [é",
            "/// @param {a",
            "FUNCTION F = (,,,",
        ];
        for t in broken {
            for q in [t.to_string(), t.repeat(300)] {
                defined_functions(&q);
                parse_doc(&q);
                rename_doc_param(&q, "é", "x");
                user_function("F", &q, &q);
                for at in 0..q.len().min(40) + 2 {
                    function_at(&q, at);
                    doc_above(&q, at);
                }
            }
        }
    }
}
