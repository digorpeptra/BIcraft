//! `cargo xtask messages` (a step of `cargo xtask ci`): what BIcraft says when it refuses or fails can
//! be read by somebody who does not know the program, for what a program can tell. `--list` prints
//! every text found where an error's stands, to be read.
//!
//! Role: check error text
//!
//! It also checks that the messages the window says in its language (`crates/ui/src/engine_phrases.rs`)
//! are still the engine's: one reworded in the engine would show in English again.
//!
//! It reads the literals of the shipped source (tests apart), on tokens, because most messages sit
//! inside `format!`. The engine's own test (`crates/engine/tests/hostile_params.rs`) reads the
//! messages the commands really give.

use proc_macro2::{Delimiter, TokenStream, TokenTree};

/// A literal of the source.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Text {
    line: usize,
    text: String,
    /// It stands where an error's text does.
    error: bool,
}

/// Calls whose texts are errors.
const ERRORS: &[&str] = &[
    "Err",
    "ok_or",
    "ok_or_else",
    "map_err",
    "bail",
    "err",
    "fail",
    "error",
];

/// Messages that show a value as the program writes it (`{x:?}`), by file: names and characters in
/// quotation marks, and the answers of a server that breaks its own protocol.
const SHOWN_AS_WRITTEN: &[&str] = &[
    "apps/bicraft-cli/src/diff_cmd.rs",
    "crates/deltasharing/src/table.rs",
    "crates/kusto/src/kql.rs",
    "crates/pbip/src/lib.rs",
    "crates/pbir/src/paths.rs",
    "crates/postgres/src/conn.rs",
    "crates/render/src/pdf_read.rs",
    "crates/scripts/src/exchange.rs",
    "crates/sqlite/src/schema.rs",
    "crates/sqlite/src/write/mod.rs",
    "crates/tmdl/src/lib.rs",
    "crates/vertipaq/src/encode/ids.rs",
    "crates/view/src/contrast.rs",
];

pub fn cmd(args: &[String]) -> Result<(), String> {
    let list = args.iter().any(|a| a == "--list");
    let root = crate::root();
    let (mut read, mut problems) = (0usize, Vec::new());
    let mut written = std::collections::BTreeSet::new();
    let (mut said, mut engine) = (Vec::new(), String::new());
    for f in crate::conflicts::tracked(&root)? {
        if !shipped(&f) {
            continue;
        }
        let Ok(source) = std::fs::read_to_string(root.join(&f)) else {
            continue;
        };
        let tokens: TokenStream = source.parse().map_err(|e| format!("{f}: {e}"))?;
        let mut out = Vec::new();
        texts(tokens, false, &mut out);
        if f == PHRASES {
            said = std::mem::take(&mut out);
        } else if !f.starts_with("crates/ui/") {
            for t in &out {
                engine.push(HOLE);
                engine.push_str(&holes(&t.text));
            }
        }
        for t in out.iter().filter(|t| t.error) {
            read += 1;
            if list {
                println!("{f}:{}\t{}", t.line, t.text.replace('\n', "\\n"));
            }
            match fault(&t.text) {
                Some(AS_WRITTEN) if SHOWN_AS_WRITTEN.contains(&f.as_str()) => {
                    written.insert(f.clone());
                }
                Some(why) => problems.push(format!("{f}:{}: {why}: {}", t.line, t.text)),
                None => {}
            }
        }
    }
    // the names of Microsoft's rules, which the engine reads from their file
    let rules = std::fs::read_to_string(root.join(RULES)).map_err(|e| format!("{RULES}: {e}"))?;
    let rules: Vec<serde_json::Value> = serde_json::from_str(&rules).map_err(|e| format!("{RULES}: {e}"))?;
    for name in rules.iter().filter_map(|r| r.get("Name")?.as_str()) {
        engine.push(HOLE);
        engine.push_str(name);
    }
    for f in SHOWN_AS_WRITTEN.iter().filter(|f| !written.contains(**f)) {
        problems.push(format!(
            "xtask/src/messages.rs: `{f}` shows no value as written any more: remove it from the list"
        ));
    }
    // (English and French in turn)
    for t in said.iter().step_by(2) {
        if let Some(gone) = holes(&t.text).split(HOLE).find(|w| !written_in(&engine, w)) {
            problems.push(format!(
                "{PHRASES}:{}: no message says “{gone}” any more: write the phrase as the engine does",
                t.line
            ));
        }
    }
    for w in GLUED.iter().filter(|w| engine.contains(**w)) {
        problems.push(format!(
            "xtask/src/messages.rs: “{w}” is one text of the engine now: remove it from the list"
        ));
    }
    if problems.is_empty() {
        eprintln!("messages: {read} texts of errors read, none with a fault a program can see");
        return Ok(());
    }
    for p in &problems {
        eprintln!("{p}");
    }
    Err(format!("{} message(s) to correct", problems.len()))
}

/// Microsoft's best-practice rules, as they are embedded.
const RULES: &str = "crates/bpa/rules/BPARules.json";

/// The engine's messages the window translates.
const PHRASES: &str = "crates/ui/src/engine_phrases.rs";

/// Pieces of phrases that the engine writes from several texts (`{what} name must not be empty`): the
/// app's test of everyday mistakes (`crates/ui/src/tests/engine_words_ui_tests.rs`) meets each.
const GLUED: &[&str] = &[
    "cannot be converted to a number",
    "there are no tables",
    "there are no measures",
    "there are no roles",
    "there are no bookmarks",
    "there are no hierarchies",
    "there are no perspectives",
    "there are no shared expressions",
    "not a valid package: it has no list of its parts, so it is no ZIP package or was cut short",
    "table name must not be empty",
    "column name must not be empty",
    "measure name must not be empty",
    "page name must not be empty",
    "role name must not be empty",
    "annotation name must not be empty",
    "bookmark name must not be empty",
    "bookmark group name must not be empty",
    "calculation item name must not be empty",
    "hierarchy name must not be empty",
    "level name must not be empty",
    "perspective name must not be empty",
    "query name must not be empty",
    "query group name must not be empty",
    "shared expression name must not be empty",
    "model name must not be empty",
    "unknown table or variable",
    "takes at least",
    "is a reserved word in DAX and cannot qualify a column without quotes (quote the table name",
    "is a reserved word in DAX and cannot be an unquoted table reference (quote the table name",
    "expects a column reference (Table[Column]) here, got",
    "an arithmetic operator: the text",
    "a comparison cannot compare a",
    "M syntax error at line",
    "M evaluation error: Expression.Error",
    "M evaluation error: DataFormat.Error",
    "M evaluation error: DataSource.Error",
    "The file is not a valid PDF file",
    "The file is not a valid Parquet file",
    "— at step",
    "The step changes a column's type, but the value is not a",
];

/// Stands for a value in a message.
const HOLE: char = '\u{1}';

/// `text` with [`HOLE`] in place of each `{…}`; a brace written twice is a brace.
fn holes(text: &str) -> String {
    let text = text.replace("{{", "\u{2}").replace("}}", "\u{3}");
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        out.push(HOLE);
        rest = after.split_once('}').map_or("", |(_, r)| r);
    }
    out.push_str(rest);
    out.replace('\u{2}', "{").replace('\u{3}', "}")
}

/// Whether the engine's texts hold `words`, a piece of a phrase between two values. A piece too short
/// to tell one message from another counts as held.
fn written_in(engine: &str, words: &str) -> bool {
    const SHORT: usize = 10;
    let words = words.trim_matches([' ', '`', '\'', '"', '(', ')', ':', ';', ',', '.', '[', ']']);
    words.len() < SHORT || engine.contains(words) || GLUED.contains(&words)
}

const AS_WRITTEN: &str = "shows a value as the program writes it (`{…:?}`)";

/// What is wrong with an error's text.
fn fault(text: &str) -> Option<&'static str> {
    let debug = |t: &str| {
        t.match_indices(":?}")
            .chain(t.match_indices(":#?}"))
            .any(|(i, _)| t.get(..i).is_some_and(|b| b.contains('{')))
    };
    // a literal continued on the next line without its `\`, or with spaces before it
    let gap = text
        .lines()
        .map(str::trim)
        .any(|l| l.contains("   ") && !l.contains("{nl}"));
    if gap || text.lines().skip(1).any(|l| l.starts_with("        ")) {
        Some("has a run of spaces inside")
    } else if debug(text) {
        Some(AS_WRITTEN)
    } else if text.contains(".rs:") || text.contains("::{") {
        Some("names the program's source")
    } else {
        None
    }
}

/// Whether a file's texts can reach a user.
fn shipped(f: &str) -> bool {
    let name = f.rsplit('/').next().unwrap_or(f);
    f.ends_with(".rs")
        && (f.starts_with("crates/") || f.starts_with("apps/"))
        // `m/tests_columns/pieces.rs` is a test as `m/tests_columns.rs` is
        && !["/tests/", "/tests_", "/examples/", "/benches/"]
            .iter()
            .any(|d| f.contains(d))
        && !name.starts_with("tests")
        && !name.ends_with("_tests.rs")
        && !["fake.rs", "build.rs"].contains(&name)
}

fn texts(ts: TokenStream, error: bool, out: &mut Vec<Text>) {
    let toks: Vec<TokenTree> = ts.into_iter().collect();
    let mut i = 0;
    while let Some(t) = toks.get(i) {
        match t {
            TokenTree::Punct(p) if p.as_char() == '#' => {
                // `#[…]` or `#![…]`
                let at = match toks.get(i + 1) {
                    Some(TokenTree::Punct(p)) if p.as_char() == '!' => i + 2,
                    _ => i + 1,
                };
                if let Some(TokenTree::Group(g)) = toks.get(at)
                    && g.delimiter() == Delimiter::Bracket
                {
                    let attribute = g.stream().to_string().replace(' ', "");
                    if attribute == "cfg(test)" || attribute == "test" {
                        i = after_item(&toks, at + 1);
                        continue;
                    }
                    if attribute.starts_with("error(") {
                        texts(g.stream(), true, out);
                    }
                    i = at + 1;
                    continue;
                }
            }
            TokenTree::Group(g) => {
                let name = match i.checked_sub(1).and_then(|k| toks.get(k)) {
                    Some(TokenTree::Ident(n)) => n.to_string(),
                    _ => String::new(),
                };
                texts(g.stream(), error || ERRORS.contains(&name.as_str()), out);
            }
            TokenTree::Literal(l) => {
                let tokens = TokenStream::from(TokenTree::Literal(l.clone()));
                if let Ok(s) = syn::parse2::<syn::LitStr>(tokens) {
                    out.push(Text {
                        line: l.span().start().line,
                        text: s.value(),
                        error,
                    });
                }
            }
            _ => {}
        }
        i += 1;
    }
}

/// The index past the item at `i`: its braces or its semicolon.
fn after_item(toks: &[TokenTree], mut i: usize) -> usize {
    while let Some(t) = toks.get(i) {
        i += 1;
        match t {
            TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => break,
            TokenTree::Punct(p) if p.as_char() == ';' => break,
            _ => {}
        }
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phrase_the_engine_no_longer_writes_is_found() {
        let engine = holes("table `{}` has no column named {{x}} `{name}`");
        assert!(engine.contains("no column named {x}"), "{engine}");
        let held = |phrase: &str| holes(phrase).split(HOLE).all(|w| written_in(&engine, w));
        assert!(held("table `{table}` has no column named"));
        assert!(!held("table `{table}` is without a column"));
    }

    #[test]
    fn a_message_nobody_can_read_is_found_and_a_test_is_not_read() {
        let source = r#"
            fn f() -> Result<(), String> {
                let layout = "a          b";
                g().map_err(|e| format!("cannot read {e:?}"))?;
                Err("the file is
                     too large".into())
            }
            #[error("{0}: not a file")]
            struct E(String);
            #[cfg(test)]
            mod tests { fn t() { let _: Result<(), _> = Err("x {e:?}"); } }
        "#;
        let mut out = Vec::new();
        texts(source.parse().unwrap(), false, &mut out);
        assert!(shipped("crates/data/src/m/columns.rs"));
        assert!(!shipped("crates/data/src/m/tests_columns/pieces.rs"));
        let faults: Vec<_> = out.iter().filter(|t| t.error).map(|t| fault(&t.text)).collect();
        assert_eq!(
            faults,
            [Some(AS_WRITTEN), Some("has a run of spaces inside"), None]
        );
    }
}
