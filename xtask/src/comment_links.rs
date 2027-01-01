//! The pages and sections that the comments of the code name: part of `cargo xtask docs`. A comment
//! that names a page, then a section between quotes, leads to a page that exists and to a heading of it, or to a
//! passage that opens with these words in bold.
//!
//! Role: validate text

use std::collections::HashMap;
use std::path::Path;

use crate::plan_check::{headings, prose_lines, without_code_marks};

/// The files whose comments are read, by the end of their name.
const SOURCES: &[&str] = &[
    ".rs", ".toml", ".yml", ".yaml", ".ts", ".js", ".mjs", ".sh", ".ps1", ".py",
];

/// The maintainers' own scripts, left out: they speak of private notes too.
const LEFT_OUT: &str = "oracles/";

/// What starts a comment. A `#` counts only at the start of a line or after a space.
const MARKS: &[&str] = &["//!", "///", "//", "#", "*"];

/// How many lines after the page's name its section may take.
const WRAPPED: usize = 3;

/// A page named by a comment, with the section named after it.
#[derive(Debug, PartialEq)]
struct Mention {
    line: usize,
    page: String,
    section: Option<String>,
}

/// The comments that lead nowhere, as `file:line: why`.
pub fn check(root: &Path) -> Vec<String> {
    let files = match crate::conflicts::tracked(root) {
        Ok(f) => f,
        Err(e) => return vec![e],
    };
    let mut pages = HashMap::new();
    let mut out = Vec::new();
    for file in files {
        if file.starts_with(LEFT_OUT) || !SOURCES.iter().any(|s| file.ends_with(s)) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(root.join(&file)) else {
            continue;
        };
        for m in mentions(&text) {
            let sections = pages.entry(m.page.clone()).or_insert_with(|| {
                std::fs::read_to_string(root.join(&m.page))
                    .ok()
                    .map(|t| sections(&t))
            });
            if let Some(why) = problem(&m, sections.as_deref()) {
                out.push(format!("{file}:{}: {why}", m.line));
            }
        }
    }
    out
}

/// What is wrong with a mention, given the sections of its page (`None`: no such page).
fn problem(m: &Mention, sections: Option<&[String]>) -> Option<String> {
    let Some(sections) = sections else {
        return Some(format!("the comment names {}, which does not exist", m.page));
    };
    let wanted = m.section.as_deref()?;
    (!sections.iter().any(|s| s.starts_with(wanted))).then(|| {
        format!(
            "the comment names a section \"{wanted}\" that {} does not have",
            m.page
        )
    })
}

/// The names a comment may give to a part of a page: its headings, with and without their number,
/// and its passages in bold.
fn sections(page: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (_, heading, _) in headings(page) {
        let name = without_code_marks(&heading);
        let bare = name.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        if bare.len() < name.len() {
            out.push(bare.trim().to_owned());
        }
        out.push(name);
    }
    for (_, line) in prose_lines(page) {
        out.extend(
            line.split("**")
                .skip(1)
                .step_by(2)
                .map(|bold| without_code_marks(bold).trim().to_owned()),
        );
    }
    out
}

/// The text of `line` after its comment mark, when it is nothing but a comment.
fn comment(line: &str) -> Option<&str> {
    let t = line.trim_start();
    MARKS.iter().find_map(|m| t.strip_prefix(m)).map(str::trim)
}

/// Whether a comment has begun before the byte `at` of `line`.
fn in_comment(line: &str, at: usize) -> bool {
    let before = line.get(..at).unwrap_or("");
    comment(line).is_some() || before.contains("// ") || before.contains(" # ")
}

/// Every page that a comment of `text` names.
fn mentions(text: &str) -> Vec<Mention> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        for (at, _) in line.match_indices("docs/") {
            let rest = line.get(at..).unwrap_or("");
            let len = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || "/._-".contains(c)))
                .unwrap_or(rest.len());
            // a sentence may end after the name
            let page = rest.get(..len).unwrap_or("").trim_end_matches('.');
            let opens_a_word = line
                .get(..at)
                .and_then(|b| b.chars().next_back())
                .is_some_and(|c| c.is_alphanumeric() || "/._-".contains(c));
            if opens_a_word || !page.ends_with(".md") || !in_comment(line, at) {
                continue;
            }
            let mut after = rest.get(page.len()..).unwrap_or("").to_owned();
            for next in lines.iter().skip(i + 1).take(WRAPPED) {
                let Some(more) = comment(next) else { break };
                after.push(' ');
                after.push_str(more);
            }
            out.push(Mention {
                line: i + 1,
                page: page.to_owned(),
                section: section(&after),
            });
        }
    }
    out
}

/// The section named right after a page: `, "Its name"`, ` ("Its name")` or ` *Its name*`.
fn section(after: &str) -> Option<String> {
    let t = after.strip_prefix('`').unwrap_or(after);
    let t = t.strip_prefix(',').unwrap_or(t).trim_start();
    let t = t.strip_prefix('(').unwrap_or(t);
    let mark = ['"', '*'].into_iter().find(|m| t.starts_with(*m))?;
    let (name, _) = t.strip_prefix(mark)?.split_once(mark)?;
    Some(without_code_marks(name).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "# Page\n\n## 6. Writing the `x` part (2026)\n\n**One value.** Read alone.\n\n\
                        ```sh\n# not a heading\n```\n";

    fn wrong(source: &str) -> Vec<usize> {
        let names = sections(PAGE);
        // written `@p.md`, so that the check does not read these lines as comments of this file
        mentions(&source.replace('@', "docs/"))
            .iter()
            .filter(|m| problem(m, (m.page == "docs/p.md").then_some(&names)).is_some())
            .map(|m| m.line)
            .collect()
    }

    #[test]
    fn a_comment_leads_to_a_section_that_is_there() {
        assert!(wrong("//! See @p.md.\n/// (`@p.md`, \"Writing the `x`\n/// part\")\n").is_empty());
        assert!(wrong("let a = 1; // @p.md *One value*\n  # @p.md, \"6. Writing\"\n").is_empty());
        assert_eq!(
            wrong("//! @p.md, \"Reading\n//! the part\"\n\n// @p.md (\"not a heading\")\n"),
            [1, 4]
        );
        assert_eq!(wrong("// @gone.md\n"), [1]);
    }

    #[test]
    fn only_comments_and_whole_paths_are_read() {
        assert!(wrong("let p = \"@gone.md\";\n// ../@gone.md and https://a.b/@gone.md\n").is_empty());
        // what is quoted further on is not the page's section
        assert!(wrong("// @p.md says so, and \"another thing\"\n").is_empty());
    }
}
