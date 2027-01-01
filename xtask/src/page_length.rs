//! Pages stay short: part of `cargo xtask docs`. A page for people, reached from the README, from the
//! first three doors of `docs/README.md` (use, server, agents) or from the user guide's front page, has at
//! most [`LIMIT`] lines. A page of the code (`docs/dev/`) has at most [`LIMIT_CODE`]. What a developer
//! needs goes to `docs/dev/`, the past to `docs/history/`.
//!
//! Role: validate text

use std::collections::BTreeSet;
use std::path::Path;

use crate::plan_check::{link_targets, prose_lines, resolve};

/// The most lines a page for people has.
const LIMIT: usize = 300;

/// The most lines a page of the code has: one subject, read in one sitting. The pages written again
/// against the code came out between 200 and 700 lines, whatever their length before; what passes that is
/// two subjects, or a log.
const LIMIT_CODE: usize = 700;

/// The folder of the pages of the code.
pub const CODE: &str = "docs/dev/";

/// The pages of the code already longer, with their length. The list only shrinks: a page that grows
/// fails, and so does one that lost more than [`SLACK`] lines until its number here follows it.
const LONG_CODE: &[(&str, usize)] = &[("docs/dev/engine.md", 1283), ("docs/dev/interface.md", 1202)];

/// How many lines a listed page may lose before its number is written again, so that small corrections
/// on parallel branches do not all touch the list.
const SLACK: usize = 20;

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
    (
        "docs/agents/commands.md",
        "a generated reference, one section a command",
    ),
    (
        "docs/inspiration.md",
        "a gallery, one picture a page of the report",
    ),
    ("docs/templates.md", "a gallery, one block a template"),
    ("docs/visuals.md", "a catalogue, one section a visual"),
];

/// The pages that are too long, and the entries of the two lists nothing needs. `tracked` is every file
/// of the repository.
pub fn check(root: &Path, tracked: &[String]) -> Vec<String> {
    let (pages, mut out) = for_people(root);
    let count = |p: String| {
        let text = std::fs::read_to_string(root.join(&p)).ok()?;
        Some((p, text.lines().count()))
    };
    let lengths: Vec<(String, usize)> = pages.into_iter().filter_map(count).collect();
    out.extend(problems(&lengths, LONGER));
    let code: Vec<(String, usize)> = tracked
        .iter()
        .filter(|f| f.starts_with(CODE) && f.ends_with(".md"))
        .cloned()
        .filter_map(count)
        .collect();
    out.extend(problems_of_the_code(&code, LONG_CODE));
    out
}

/// The pages for people, and what could not be read to find them.
pub fn for_people(root: &Path) -> (BTreeSet<String>, Vec<String>) {
    let mut out = Vec::new();
    let mut pages = BTreeSet::new();
    for front in [README, DOORS, GUIDE] {
        match std::fs::read_to_string(root.join(front)) {
            Ok(text) if front == DOORS => pages.extend(linked(front, first_doors(&text))),
            Ok(text) => pages.extend(linked(front, &text)),
            Err(e) => out.push(format!("{front}: {e}")),
        }
    }
    (pages, out)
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
pub fn linked(from: &str, text: &str) -> BTreeSet<String> {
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

/// The pages of the code against [`LIMIT_CODE`] and the list of those that were longer.
fn problems_of_the_code(lengths: &[(String, usize)], long: &[(&str, usize)]) -> Vec<String> {
    const LIST: &str = "LONG_CODE, xtask/src/page_length.rs";
    let mut out = Vec::new();
    for (page, lines) in lengths {
        let held = long.iter().find(|(p, _)| p == page).map(|(_, n)| *n);
        match held {
            None if *lines > LIMIT_CODE => out.push(format!(
                "{page}: {lines} lines, a page of the code has {LIMIT_CODE} at most: say how it works today, once, \
                 the past goes to docs/history/ and the progress log"
            )),
            Some(held) if *lines > held => out.push(format!(
                "{page}: {lines} lines, it had {held} and is too long already: take out as much as you add ({LIST})"
            )),
            Some(held) if *lines > LIMIT_CODE && lines + SLACK < held => out.push(format!(
                "{page}: {lines} lines, shorter than its entry of {held}: write {lines} there ({LIST})"
            )),
            _ => {}
        }
    }
    for (page, _) in long {
        if !lengths.iter().any(|(p, lines)| p == page && *lines > LIMIT_CODE) {
            out.push(format!(
                "{page}: no longer a long page of the code, take it off the list ({LIST})"
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_page_of_the_code_only_gets_shorter() {
        let found = |lines: usize, long: &[(&str, usize)]| {
            problems_of_the_code(&[("docs/dev/a.md".to_owned(), lines)], long).len()
        };
        let held = LIMIT_CODE + 100;
        let list = [("docs/dev/a.md", held)];
        assert_eq!(found(LIMIT_CODE, &[]), 0);
        assert_eq!(found(LIMIT_CODE + 1, &[]), 1, "a new long page");
        assert_eq!(found(held, &list), 0);
        assert_eq!(found(held + 1, &list), 1, "it grew");
        assert_eq!(found(held - SLACK, &list), 0, "a small cut");
        assert_eq!(found(held - SLACK - 1, &list), 1, "the number follows it");
        assert_eq!(found(LIMIT_CODE, &list), 1, "the entry is not needed");
    }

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
