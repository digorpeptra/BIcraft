//! The pages a visitor opens stay short: part of `cargo xtask docs`. A page reached from the README,
//! from the first three doors of `docs/README.md` (use, server, agents) or from the user guide's front
//! page has at most [`LIMIT`] lines. What a developer needs goes to `docs/dev/`, the past to
//! `docs/history/`.
//!
//! Role: validate text

use std::collections::BTreeSet;
use std::path::Path;

use crate::plan_check::{link_targets, prose_lines, resolve};

/// The most lines a page for people has.
const LIMIT: usize = 300;

const README: &str = "README.md";
const DOORS: &str = "docs/README.md";
const GUIDE: &str = "docs/guide/README.md";

/// How many of the doors lead to pages for people: the last one is for those who work on the code.
const DOORS_FOR_PEOPLE: usize = 3;

/// Pages that may be longer, each with its reason. An entry that is no longer needed fails.
const LONGER: &[(&str, &str)] = &[
    ("THIRD_PARTY_NOTICES.md", "the notices the licences require"),
    (
        "docs/agents/commands-ui.md",
        "a generated list, one row a command",
    ),
    ("docs/benchmarks.md", "waits for its own rewriting"),
    (
        "docs/inspiration.md",
        "a gallery, one picture a page of the report",
    ),
    ("docs/templates.md", "a gallery, one block a template"),
    ("docs/visuals.md", "a catalogue, one section a visual"),
    // the server's and the agents' pages wait for their own rewriting
    ("docs/agents/ci-tests.md", "waits for its rewriting"),
    ("docs/agents/mcp.md", "waits for its rewriting"),
    ("docs/server/auth.md", "waits for its rewriting"),
    ("docs/server/embedding.md", "waits for its rewriting"),
    ("docs/server/kubernetes.md", "waits for its rewriting"),
    ("docs/server/server-mode.md", "waits for its rewriting"),
    ("docs/server/web-deployment.md", "waits for its rewriting"),
];

/// The pages for people that are too long, and the entries of [`LONGER`] nothing needs.
pub fn check(root: &Path) -> Vec<String> {
    let read = |page: &str| std::fs::read_to_string(root.join(page)).ok();
    let mut out = Vec::new();
    let mut pages = BTreeSet::new();
    for front in [README, DOORS, GUIDE] {
        match read(front) {
            Some(text) if front == DOORS => pages.extend(linked(front, first_doors(&text))),
            Some(text) => pages.extend(linked(front, &text)),
            None => out.push(format!("{front}: cannot be read")),
        }
    }
    let lengths: Vec<(String, usize)> = pages
        .into_iter()
        .filter_map(|p| read(&p).map(|t| (p, t.lines().count())))
        .collect();
    out.extend(problems(&lengths, LONGER));
    out
}

/// `docs/README.md` up to the door of those who work on the code.
fn first_doors(text: &str) -> &str {
    let end = text
        .match_indices("\n## ")
        .nth(DOORS_FOR_PEOPLE)
        .map_or(text.len(), |(at, _)| at);
    text.get(..end).unwrap_or(text)
}

/// The Markdown pages of the repository `text`, the page `from`, links to.
fn linked(from: &str, text: &str) -> BTreeSet<String> {
    prose_lines(text)
        .into_iter()
        .flat_map(|(_, line)| link_targets(line))
        .filter(|t| !t.contains("://"))
        .filter_map(|t| resolve(from, t.split('#').next().unwrap_or("")))
        .filter(|p| p.ends_with(".md"))
        .collect()
}

fn problems(lengths: &[(String, usize)], longer: &[(&str, &str)]) -> Vec<String> {
    let mut out = Vec::new();
    for (page, lines) in lengths {
        if *lines > LIMIT && !longer.iter().any(|(p, _)| p == page) {
            out.push(format!(
                "{page}: {lines} lines, a page for people has {LIMIT} at most: move the detail to docs/dev/, \
                 the past to docs/history/ (xtask/src/page_length.rs)"
            ));
        }
    }
    for (page, _) in longer {
        if !lengths.iter().any(|(p, lines)| p == page && *lines > LIMIT) {
            out.push(format!(
                "{page}: no longer a long page for people, take it off the list of xtask/src/page_length.rs"
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_page_fails_unless_it_is_listed() {
        let pages = [
            ("docs/a.md".to_owned(), LIMIT + 1),
            ("docs/b.md".to_owned(), LIMIT),
        ];
        assert_eq!(problems(&pages, &[]).len(), 1);
        assert!(problems(&pages, &[("docs/a.md", "a list")]).is_empty());
        // a page that became short, or that nobody is sent to, leaves the list
        let p = problems(
            &pages,
            &[
                ("docs/a.md", "a list"),
                ("docs/b.md", "a list"),
                ("docs/c.md", "a list"),
            ],
        );
        assert_eq!(p.len(), 2, "{p:?}");
    }

    #[test]
    fn the_door_of_the_code_is_not_for_people() {
        let text = "# Docs\n\n## Use\n[a](a.md#top)\n\n## Serve\n[b](server/b.md)\n\n## Drive\n[c](../c.md)\n\n## Code\n[d](dev/d.md)\n";
        let pages = linked("docs/README.md", first_doors(text));
        assert_eq!(Vec::from_iter(pages), ["c.md", "docs/a.md", "docs/server/b.md"]);
    }
}
