//! The shape of a query: its functions, its operators and the order of its steps, with every text, number and
//! name of its author's replaced and its comments left out. What stays is known; nothing is searched for.
//!
//! Role: sanitize m-expression (vocabulary)

use std::collections::HashMap;

use super::catalog::{LibraryName, is_keyword, library_name};
use super::lexer::{Tok, tokenize};
use crate::Limits;

/// The fields and values of the options of the functions, of the navigation tables and of a parameter's
/// description, which every query has alike.
const WORDS: &[&str] = &[
    "Any",
    "BufferMode",
    "Catalog",
    "Columns",
    "CommandTimeout",
    "ConnectionTimeout",
    "Content",
    "CreateNavigationProperties",
    "CsvStyle",
    "Cube",
    "Data",
    "Database",
    "Delimiter",
    "EnableFolding",
    "Encoding",
    "ExtraValues",
    "Folder",
    "Function",
    "Headers",
    "HierarchicalNavigation",
    "Implementation",
    "IsParameterQuery",
    "IsParameterQueryRequired",
    "Item",
    "Kind",
    "Name",
    "Query",
    "QuoteStyle",
    "Record",
    "RelativePath",
    "Schema",
    "Sheet",
    "Signature",
    "Table",
    "Text",
    "Timeout",
    "Type",
    "Value",
    "View",
];
/// The names of the values' types, as `type` takes them.
const TYPES: &[&str] = &[
    "action",
    "any",
    "anynonnull",
    "binary",
    "date",
    "datetime",
    "datetimezone",
    "duration",
    "function",
    "list",
    "logical",
    "none",
    "null",
    "number",
    "record",
    "table",
    "text",
    "time",
];

/// Gives the same number to what is the same, over the queries of one model.
#[derive(Debug, Default)]
pub struct Shapes {
    names: HashMap<String, usize>,
    texts: HashMap<String, usize>,
}

fn numbered(all: &mut HashMap<String, usize>, s: &str) -> usize {
    let next = all.len().saturating_add(1);
    *all.entry(s.to_string()).or_insert(next)
}

impl Shapes {
    /// The shape of `src`; `None` when it does not read as M. A name or a text stays when `known` says so: those of
    /// the model's own objects. The others become `step_1`, `"literal_1"`…, a number of more than two digits 0.
    pub fn of(&mut self, src: &str, known: &dyn Fn(&str) -> bool, limits: &Limits) -> Option<String> {
        let toks = tokenize(src, limits).ok()?;
        let mut out = String::with_capacity(src.len());
        let mut from = 0usize;
        let mut skip = 0usize;
        for (i, t) in toks.iter().enumerate() {
            // (a name of several words is written once)
            if skip > 0 {
                skip = skip.saturating_sub(1);
                from = t.end;
                continue;
            }
            out.push_str(&between(src.get(from..t.start)?));
            from = t.end;
            let own = src.get(t.start..t.end)?;
            match &t.tok {
                Tok::Eof => break,
                Tok::Punct(_) | Tok::Hash(_) => out.push_str(own),
                Tok::Number(_) => {
                    let short = own.len() <= 2 && own.bytes().all(|b| b.is_ascii_digit());
                    out.push_str(if short { own } else { "0" });
                }
                Tok::Text(s) => {
                    if known(s) || WORDS.contains(&s.as_str()) || !s.chars().any(char::is_alphanumeric) {
                        out.push_str(own);
                    } else {
                        out.push_str(&format!("\"literal_{}\"", numbered(&mut self.texts, s)));
                    }
                }
                Tok::Quoted(s) => {
                    if known(s) {
                        out.push_str(own);
                    } else {
                        out.push_str(&self.name(s));
                    }
                }
                Tok::Ident(s) => {
                    let before = i.checked_sub(1).and_then(|p| toks.get(p));
                    let opens = before.is_some_and(|p| matches!(p.tok, Tok::Punct("[" | ",")));
                    let words = toks.get(i..)?.iter().take_while(|t| is_word(&t.tok)).count();
                    let ends = toks
                        .get(i.saturating_add(words))
                        .is_some_and(|t| matches!(t.tok, Tok::Punct("]" | "=")));
                    if opens && words > 1 && ends {
                        // `[Order Date]`: a field's name of several words
                        let last = toks.get(i.saturating_add(words).checked_sub(1)?)?;
                        let whole = src.get(t.start..last.end)?;
                        if known(whole) {
                            out.push_str(whole);
                        } else {
                            out.push_str(&self.name(whole));
                        }
                        skip = words.saturating_sub(1);
                    } else if known(s) || is_common(s) {
                        out.push_str(own);
                    } else {
                        out.push_str(&self.name(s));
                    }
                }
            }
        }
        Some(out)
    }

    fn name(&mut self, s: &str) -> String {
        format!("step_{}", numbered(&mut self.names, s))
    }
}

fn is_word(t: &Tok) -> bool {
    matches!(t, Tok::Ident(_) | Tok::Number(_))
}

/// Whether `s` is a word of the language or of its library.
fn is_common(s: &str) -> bool {
    is_keyword(s)
        || s == "optional"
        || s == "nullable"
        || TYPES.contains(&s)
        || WORDS.contains(&s)
        || library_name(s) != LibraryName::Unknown
}

/// What stays of the text between two tokens: its spaces, or for a comment the line it ends.
fn between(gap: &str) -> String {
    if gap.trim().is_empty() {
        gap.to_string()
    } else if let Some((_, last)) = gap.rsplit_once('\n') {
        // (and the margin of the next one)
        let margin = last.len().saturating_sub(last.trim_start().len());
        format!("\n{}", last.get(..margin).unwrap_or_default())
    } else {
        " ".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_of_the_authors_stays() {
        let limits = Limits::default();
        let mut shapes = Shapes::default();
        let src = r##"// was: Sql.Database("old.acme.test", "Hush")
let
    Source = Sql.Database("db.acme.test", "Vault", [Query = "select * from T where Customer = 'Acme'", Trail = 7]),
    #"Kept by Ann" = Table.SelectRows(Source, each [Order Date] > #date(2024, 5, 1) and [City] = "Hidden"), /* ann */
    Pin = 90210, Acme.Token = "abc",
    Out = Table.SelectColumns(#"Kept by Ann", {"City", "Order Date"}) meta [IsParameterQuery = true, Owner = "Ann"]
in
    Out"##;
        let known = |s: &str| ["City"].contains(&s);
        let got = shapes.of(src, &known, &limits).unwrap();
        assert_eq!(
            got,
            r##"
let
    step_1 = Sql.Database("literal_1", "literal_2", [Query = "literal_3", step_2 = 7]),
    step_3 = Table.SelectRows(step_1, each [step_4] > #date(0, 5, 1) and [City] = "literal_4"),
    step_5 = 0, step_6 = "literal_5",
    step_7 = Table.SelectColumns(step_3, {"City", "literal_6"}) meta [IsParameterQuery = true, step_8 = "literal_7"]
in
    step_7"##
        );
        // the same thing has the same number in another query; one that does not read has no shape
        let other = shapes.of("Source & \"Vault\"", &known, &limits).unwrap();
        assert_eq!(other, "step_1 & \"literal_2\"");
        assert_eq!(shapes.of("let \"open", &known, &limits), None);
    }
}
