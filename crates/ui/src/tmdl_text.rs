//! The TMDL view's syntax colours: a TMDL script cut into coloured pieces, line by line, with the
//! DAX view's classes (so the theme's syntax tokens colour both editors). The shape follows the
//! TMDL syntax BIcraft reads (`docs/formats/tmdl.md`): a declaration is an object keyword (`table`,
//! `measure`, … after an optional `ref`), its name and an optional `= expression`; a property is a
//! name then `: value` or `= expression`; `///` and `//` lines are comments; the lines indented
//! below a line that ends with `=` (or between ```` ``` ```` fences) are its expression, coloured as
//! DAX. Only colours depend on this; what a script means is the engine's (`tmdl.check`).

use std::ops::Range;

use crate::dax_text::{self, Class};

/// Script commands, coloured as keywords.
const COMMANDS: &[&str] = &["createOrReplace", "ref"];
/// Objects declared without a name (coloured as keywords when alone on their line).
const BARE_OBJECTS: &[&str] = &["kpi", "calculationGroup"];

fn indent_of(line: &str) -> usize {
    line.len().saturating_sub(line.trim_start().len())
}

/// The end of the word starting at byte `i` of `line` (letters, digits, `_`, `.`).
fn word_end(line: &str, i: usize) -> usize {
    line.get(i..)
        .and_then(|r| {
            r.char_indices()
                .find(|(_, c)| !(c.is_alphanumeric() || *c == '_' || *c == '.'))
                .map(|(k, _)| i + k)
        })
        .unwrap_or(line.len())
}

/// The end of an object name starting at byte `i`: a quoted `'…'` (a doubled quote stays inside),
/// else up to ` =`, `:` or the end of the line.
fn name_end(line: &str, i: usize) -> usize {
    let b = line.as_bytes();
    if b.get(i) == Some(&b'\'') {
        let mut j = i + 1;
        while j < b.len() {
            if b.get(j) == Some(&b'\'') {
                if b.get(j + 1) == Some(&b'\'') {
                    j += 2;
                    continue;
                }
                return j + 1;
            }
            j += 1;
        }
        return b.len();
    }
    line.get(i..)
        .and_then(|r| r.find(['=', ':']).map(|k| i + k))
        .map_or(line.len(), |e| {
            // trailing blanks before `=` stay plain
            let s = line.get(i..e).unwrap_or("");
            i + s.trim_end().len()
        })
}

/// A value after `:`: a string, a number, a boolean, else plain.
fn value_class(v: &str) -> Class {
    let v = v.trim();
    if v.starts_with('"') {
        Class::String
    } else if v.parse::<f64>().is_ok() {
        Class::Number
    } else if v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("false") {
        Class::Keyword
    } else {
        Class::Plain
    }
}

/// `line`'s pieces, shifted by `at` (its byte offset in the script). `expr`: the part after
/// `=` is an expression (DAX colours).
fn line_pieces(line: &str, at: usize, out: &mut Vec<(Range<usize>, Class)>) -> bool {
    let push = |out: &mut Vec<(Range<usize>, Class)>, r: Range<usize>, c: Class| {
        if r.start < r.end {
            out.push((at + r.start..at + r.end, c));
        }
    };
    let start = indent_of(line);
    let body = line.get(start..).unwrap_or("");
    push(out, 0..start, Class::Plain);
    if body.starts_with("//") {
        push(out, start..line.len(), Class::Comment);
        return false;
    }
    let mut i = start;
    let mut first = word_end(line, i);
    if first == i {
        // not a word: plain (a stray character), DAX after `=`
        return expression_after(line, i, at, out);
    }
    let word = line.get(i..first).unwrap_or("");
    let after = line.get(first..).unwrap_or("").trim_start();
    // a property: `name: value`, `name = expression`, or a bare flag (`isHidden`); a bare object
    // keyword (`kpi`, `calculationGroup`) or command declares
    let bare = after.is_empty()
        && !COMMANDS.contains(&word)
        && !BARE_OBJECTS.iter().any(|o| o.eq_ignore_ascii_case(word));
    if after.starts_with(':') || after.starts_with('=') || bare {
        push(out, i..first, Class::Column);
        if after.starts_with(':') {
            let colon = line
                .get(first..)
                .and_then(|r| r.find(':'))
                .map_or(first, |k| first + k);
            push(out, first..colon + 1, Class::Plain);
            let v = line.get(colon + 1..).unwrap_or("");
            push(out, colon + 1..line.len(), value_class(v));
            return false;
        }
        return expression_after(line, first, at, out);
    }
    // a declaration: [ref] keyword [name] [= expression]
    push(out, i..first, Class::Keyword);
    if word == "ref" {
        i = first + indent_of(line.get(first..).unwrap_or(""));
        push(out, first..i, Class::Plain);
        first = word_end(line, i);
        push(out, i..first, Class::Keyword);
    }
    let gap = first + indent_of(line.get(first..).unwrap_or(""));
    push(out, first..gap, Class::Plain);
    let end = name_end(line, gap);
    push(out, gap..end, Class::Plain);
    expression_after(line, end, at, out)
}

/// From byte `from` of `line`: `= expression` (the `=` plain, the rest as DAX), else plain.
/// Whether the line ends with `=` (its expression is on the lines below).
fn expression_after(line: &str, from: usize, at: usize, out: &mut Vec<(Range<usize>, Class)>) -> bool {
    let rest = line.get(from..).unwrap_or("");
    let Some(k) = rest.find('=') else {
        if from < line.len() {
            out.push((at + from..at + line.len(), Class::Plain));
        }
        return false;
    };
    let eq = from + k;
    if from < eq + 1 {
        out.push((at + from..at + eq + 1, Class::Plain));
    }
    let expr = line.get(eq + 1..).unwrap_or("");
    if expr.trim().is_empty() {
        if eq + 1 < line.len() {
            out.push((at + eq + 1..at + line.len(), Class::Plain));
        }
        return true;
    }
    dax(expr, at + eq + 1, out);
    expr.trim() == "```"
}

/// `text` (at byte `at` of the script) with the DAX colours.
fn dax(text: &str, at: usize, out: &mut Vec<(Range<usize>, Class)>) {
    for (r, c) in dax_text::pieces(text) {
        let c = if c == Class::Operator { Class::Plain } else { c };
        out.push((at + r.start..at + r.end, c));
    }
}

/// The script cut into pieces covering it in order, each with its class.
pub fn pieces(text: &str) -> Vec<(Range<usize>, Class)> {
    let mut out = Vec::new();
    let mut at = 0usize;
    // the indentation of the line whose expression continues below, and whether it is fenced
    // (the declaring line's indentation, fenced, the expression's indentation once seen)
    let mut block: Option<(usize, bool, Option<usize>)> = None;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\n', '\r']);
        let ind = indent_of(line);
        let blank = line.trim().is_empty();
        let closed = matches!(block, Some((_, true, _))) && line.trim() == "```";
        let inside = match block {
            _ if closed => false,
            Some((_, true, _)) => true,
            Some((_, false, _)) if blank => true,
            // the first line below sets the expression's indentation; a line indented less
            // (a property of the object) ends it
            Some((parent, false, None)) if ind > parent => {
                block = Some((parent, false, Some(ind)));
                true
            }
            Some((_, false, Some(e))) => ind >= e,
            _ => false,
        };
        if closed {
            block = None;
            if !line.is_empty() {
                out.push((at..at + line.len(), Class::Plain));
            }
        } else if inside {
            dax(line, at, &mut out);
        } else {
            block = None;
            if line_pieces(line, at, &mut out) {
                let fenced = line.trim_end().ends_with("```");
                block = Some((ind, fenced, None));
            }
        }
        if line.len() < raw.len() {
            out.push((at + line.len()..at + raw.len(), Class::Plain));
        }
        at += raw.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classes(text: &str) -> Vec<(String, Class)> {
        pieces(text)
            .into_iter()
            .filter(|(r, c)| *c != Class::Plain && text.get(r.clone()).is_some_and(|s| !s.trim().is_empty()))
            .map(|(r, c)| (text.get(r).unwrap_or("").to_string(), c))
            .collect()
    }

    #[test]
    fn pieces_cover_the_script_in_order() {
        let text = "createOrReplace\n\n\tref table 'My Sales'\n\t\tmeasure Total =\n\t\t\t\tSUM('My Sales'[Amount])\n\t\t\tformatString: \"0.0\"\n\t\t\tisHidden\n/// note\n\tfunction Half = (x : NUMERIC) => x / 2\n";
        let p = pieces(text);
        let mut at = 0;
        for (r, _) in &p {
            assert_eq!(r.start, at, "{p:?}");
            at = r.end;
        }
        assert_eq!(at, text.len());
    }

    #[test]
    fn keywords_properties_values_comments_and_dax_get_their_class() {
        let text = "createOrReplace\n\tref table Sales\n\t\tmeasure Total =\n\t\t\t\tSUM(Sales[Amount])\n\t\t\tformatString: \"0.0\"\n\t\t\tdisplayFolder: Money\n\t\t// a comment\n\t\tcolumn Year = YEAR(Sales[Date])\n\t\t\tsummarizeBy: none\n\t\t\tisKey: true\n";
        let c = classes(text);
        let find = |s: &str| c.iter().find(|(t, _)| t == s).map(|(_, c)| *c);
        assert_eq!(find("createOrReplace"), Some(Class::Keyword));
        assert_eq!(find("ref"), Some(Class::Keyword));
        assert_eq!(find("table"), Some(Class::Keyword));
        assert_eq!(find("measure"), Some(Class::Keyword));
        assert_eq!(find("SUM"), Some(Class::Function), "the expression below is DAX");
        assert_eq!(find("Sales"), Some(Class::Table));
        assert_eq!(find("formatString"), Some(Class::Column));
        assert_eq!(find(" \"0.0\""), Some(Class::String));
        assert_eq!(find("// a comment"), Some(Class::Comment));
        assert_eq!(
            find("YEAR"),
            Some(Class::Function),
            "an expression on the same line"
        );
        assert_eq!(find(" true"), Some(Class::Keyword));
        // the property after an expression block is a property again
        assert_eq!(find("summarizeBy"), Some(Class::Column));
    }

    #[test]
    fn hostile_text_never_panics() {
        for t in [
            "",
            "\n",
            "'",
            "ref",
            "ref ",
            "= =",
            "a:",
            "```",
            "\tmeasure 'x",
            "é:é=é\r\n\t\t\u{0}",
            "table T = ```\n x\n```\n",
        ] {
            let _ = pieces(t);
        }
    }
}
