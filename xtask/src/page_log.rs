//! A page says how it is, not what was done to it: part of `cargo xtask docs`. In the pages for people and in
//! `docs/dev/`, a heading holds no number of a gap or of a roadmap item, and no line has the wordings of
//! the progress log. The date of a measure or of an observation passes.
//!
//! Role: validate text

use std::path::Path;

use crate::page_length::{CODE, for_people};
use crate::plan_check::{headings, prose_lines};

/// The lines of a log found in the pages, as `page:line: why`.
pub fn check(root: &Path, tracked: &[String]) -> Vec<String> {
    let (mut pages, _) = for_people(root);
    pages.retain(|p| p.starts_with("docs/"));
    pages.extend(
        tracked
            .iter()
            .filter(|f| f.starts_with(CODE) && f.ends_with(".md"))
            .cloned(),
    );
    pages
        .iter()
        .filter_map(|p| Some((p, std::fs::read_to_string(root.join(p)).ok()?)))
        .flat_map(|(p, text)| {
            log_lines(&text)
                .into_iter()
                .map(move |(line, why)| format!("{p}:{line}: {why} (xtask/src/page_log.rs)"))
        })
        .collect()
}

/// The 1-based lines of `text` that belong to a log, with why.
fn log_lines(text: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = headings(text)
        .into_iter()
        .filter_map(|(n, heading, _)| {
            let id = item_number(&heading)?;
            Some((
                n,
                format!("the heading holds {id}: name the subject, a gap is linked in the text"),
            ))
        })
        .collect();
    for (n, line) in prose_lines(text) {
        if let Some(words) = log_wording(line) {
            out.push((
                n,
                format!("\"{words}\" is the wording of a log: say how it is, the rest goes to docs/history/roadmap-log.md"),
            ));
        }
    }
    out
}

/// The first gap (`G1408`) or roadmap item (`M11.40`) of a heading.
fn item_number(heading: &str) -> Option<&str> {
    heading
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .map(|w| w.trim_matches('.'))
        .find(|w| {
            let digits =
                |s: &str, most: usize| (1..=most).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
            w.strip_prefix('G').is_some_and(|n| n.len() > 1 && digits(n, 4))
                || w.strip_prefix('M')
                    .and_then(|n| n.split_once('.'))
                    .is_some_and(|(a, b)| digits(a, 2) && digits(b, 2))
        })
}

/// The wording of a log in a line: `done (2026-…`, `since 2026-12-31`, or a branch of an agent.
fn log_wording(line: &str) -> Option<&str> {
    // the same length in bytes, so what is found is cut in the line itself
    let lower = line.to_ascii_lowercase();
    for (opening, whole_date) in [("done (", false), ("since ", true), ("branch `claude/", false)] {
        for (at, _) in lower.match_indices(opening) {
            let after = lower.get(at + opening.len()..).unwrap_or("");
            let dated = if whole_date {
                shaped(after, "0000-00-00")
            } else {
                shaped(after, "0000-")
            };
            let starts_a_word = !lower
                .get(..at)
                .is_some_and(|b| b.ends_with(|c: char| c.is_alphanumeric()));
            if starts_a_word && (dated || opening.starts_with("branch")) {
                let end = at + opening.len() + if whole_date { 10 } else { 0 };
                return line.get(at..end);
            }
        }
    }
    None
}

/// Whether `text` starts as `shape`, whose `0` stands for any digit.
fn shaped(text: &str, shape: &str) -> bool {
    text.len() >= shape.len()
        && text
            .bytes()
            .zip(shape.bytes())
            .all(|(t, s)| if s == b'0' { t.is_ascii_digit() } else { t == s })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bad(text: &str) -> Vec<usize> {
        log_lines(text).into_iter().map(|(n, _)| n).collect()
    }

    #[test]
    fn the_lines_of_a_log_are_refused() {
        assert_eq!(bad("# Roles (G65)"), [1]);
        assert_eq!(bad("text\n\n### Signatures (M11.40, 2026-11-23)"), [3]);
        assert_eq!(bad("- **Done (2026-12-31)**: the page"), [1]);
        assert_eq!(bad("It opens the app since 2026-12-23."), [1]);
        assert_eq!(bad("é Since 2026-12-23 it opens the app."), [1]);
        assert_eq!(bad("Left on branch `claude/some-lot`."), [1]);
    }

    #[test]
    fn a_measure_and_an_example_pass() {
        assert!(bad("## Desktop 2.161 (2026-12-17)").is_empty());
        assert!(bad("0.16.2, on 2026-12-31: 40 ms on four cores").is_empty());
        assert!(bad("| G65 | the blank rows of roles |").is_empty());
        assert!(bad("## M errors, GZIP and G").is_empty());
        assert!(bad("rows since 2026 and since the last save").is_empty());
        assert!(bad("```sh\n# Done (2026-12-31)\n```").is_empty());
        assert!(bad("An abandoned (2026-12-31) file").is_empty());
    }
}
