//! Every page can be found: part of `cargo xtask docs`. From `docs/README.md`, one index names the next: a
//! `README.md` of a folder of `docs/`, or a page of `docs/agents/`, which has no front page. A page that no
//! index names is one that nobody will correct.
//!
//! Role: validate text

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::page_length::linked;

const FRONT: &str = "docs/README.md";

/// Folders with an order of their own: by date, by format, by release.
const OWN_ORDER: &[&str] = &["docs/history/", "docs/formats/", "docs/releases/"];

/// The pages no index names.
pub fn check(root: &Path, tracked: &[String]) -> Vec<String> {
    let pages: Vec<&str> = tracked
        .iter()
        .map(String::as_str)
        .filter(|f| f.starts_with("docs/") && f.ends_with(".md"))
        .collect();
    let named: BTreeMap<&str, BTreeSet<String>> = pages
        .iter()
        .filter(|p| is_index(p))
        .filter_map(|p| {
            let text = std::fs::read_to_string(root.join(p)).ok()?;
            Some((*p, linked(p, &text)))
        })
        .collect();
    lost(&pages, &named)
        .into_iter()
        .map(|p| {
            format!(
                "{p}: no index leads to it from {FRONT}: link it from the README.md of its folder, merge it in the \
                 page that holds its subject, or move it to docs/history/ (xtask/src/page_index.rs)"
            )
        })
        .collect()
}

fn is_index(page: &str) -> bool {
    page.ends_with("/README.md") || page.starts_with("docs/agents/")
}

/// The pages that no index reached from [`FRONT`] names. `named` is what each index links to.
fn lost<'a>(pages: &[&'a str], named: &BTreeMap<&str, BTreeSet<String>>) -> Vec<&'a str> {
    let mut found: BTreeSet<&str> = BTreeSet::from([FRONT]);
    let mut to_read = vec![FRONT];
    while let Some(index) = to_read.pop() {
        for page in named.get(index).into_iter().flatten() {
            if found.insert(page) {
                to_read.push(page);
            }
        }
    }
    pages
        .iter()
        .filter(|p| !OWN_ORDER.iter().any(|o| p.starts_with(o)) && !found.contains(**p))
        .copied()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_found_through_the_indexes_alone() {
        let pages = [
            FRONT,
            "docs/a.md",
            "docs/b.md",
            "docs/x/README.md",
            "docs/x/c.md",
            "docs/y/README.md",
            "docs/y/d.md",
            "docs/history/old.md",
        ];
        let to = |p: &[&str]| p.iter().map(|p| (*p).to_owned()).collect::<BTreeSet<_>>();
        let named = BTreeMap::from([
            (FRONT, to(&["docs/a.md", "docs/x/README.md"])),
            ("docs/x/README.md", to(&["docs/x/c.md"])),
            // an index nobody is sent to finds neither itself nor its pages
            ("docs/y/README.md", to(&["docs/y/d.md", "docs/y/README.md"])),
        ]);
        assert_eq!(
            lost(&pages, &named),
            ["docs/b.md", "docs/y/README.md", "docs/y/d.md"]
        );
    }
}
