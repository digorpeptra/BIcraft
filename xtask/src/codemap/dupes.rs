//! `cargo xtask map --dupes`: near-duplicate functions and repeated statement blocks ranked by
//! duplicated lines times recent churn, public items no other crate names, and functions nothing
//! names.
//! Role: find function (dupes)
//!
//! Only non-test code. A cluster's duplicated lines are its members' lines minus its longest
//! member's (what merging would save); its churn is the mean number of commits that touched its
//! files in the last 60 days (`git log`); it ranks by duplicated lines × (1 + churn). Name searches
//! count identifiers in every file of the workspace, tests and words of string literals
//! included (serde's `default = "fn"`), so a name used anywhere is not reported.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};

use super::norm::{self, Opts, Shape};
use super::purpose::Pair;
use super::{Map, md_cell, product_fns};

/// Commits per file over the last `days` days.
pub fn churn(root: &Path, days: u32) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    let output = Command::new("git")
        .current_dir(root)
        .args([
            "log",
            &format!("--since={days} days ago"),
            "--name-only",
            "--format=",
        ])
        .output();
    if let Ok(o) = output {
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let l = line.trim();
            if !l.is_empty() {
                *out.entry(l.to_string()).or_insert(0) += 1;
            }
        }
    }
    out
}

/// One function, as listed in the report.
#[derive(Debug, Clone)]
pub struct FnRef {
    pub module: usize,
    pub qual: String,
    pub line: usize,
    pub end: usize,
}

#[derive(Debug, Clone)]
pub struct Group {
    pub members: Vec<FnRef>,
    pub exact: bool,
    pub similarity: f64,
    pub dup_lines: usize,
    pub churn: usize,
    pub score: usize,
}

#[derive(Debug, Default)]
pub struct Report {
    pub clusters: Vec<Group>,
    pub blocks: Vec<Group>,
    /// (module, name, kind, line)
    pub unused_pub: Vec<(usize, String, &'static str, usize)>,
    /// (module, qualified name, line)
    pub unreferenced: Vec<(usize, String, usize)>,
    /// Pairs of functions in the same cluster, by (module, line).
    pub clustered: BTreeSet<((usize, usize), (usize, usize))>,
}

fn group(map: &Map, members: Vec<FnRef>, churn: &HashMap<String, usize>) -> Group {
    let lens: Vec<usize> = members.iter().map(|m| m.end + 1 - m.line).collect();
    let dup_lines = lens.iter().sum::<usize>() - lens.iter().max().copied().unwrap_or(0);
    let files: BTreeSet<&str> = members
        .iter()
        .filter_map(|m| map.mods.get(m.module).map(|x| x.rel.as_str()))
        .collect();
    let total: usize = files.iter().map(|f| churn.get(*f).copied().unwrap_or(0)).sum();
    let churn = total / files.len().max(1);
    Group {
        members,
        exact: false,
        similarity: 1.0,
        dup_lines,
        churn,
        score: dup_lines * (1 + churn),
    }
}

pub fn report(map: &Map, churn: &HashMap<String, usize>) -> Report {
    let fns = product_fns(map);
    let shapes: Vec<Shape> = fns
        .iter()
        .map(|(_, f)| {
            // Lookup tables (one `match` of constants) share a shape without sharing logic.
            if f.table {
                Shape {
                    tokens: Vec::new(),
                    stmts: 0,
                }
            } else {
                Shape {
                    tokens: f.tokens.clone(),
                    stmts: f.stmts,
                }
            }
        })
        .collect();
    let opts = Opts {
        min_tokens: 40,
        min_stmts: 8,
        threshold: 0.8,
    };
    let fref = |k: usize| {
        fns.get(k).map(|(i, f)| FnRef {
            module: *i,
            qual: f.qual.clone(),
            line: f.line,
            end: f.end,
        })
    };
    let mut rep = Report::default();
    let mut cluster_of: HashMap<usize, usize> = HashMap::new();
    for (ci, c) in norm::cluster(&shapes, &opts).into_iter().enumerate() {
        for m in &c.members {
            cluster_of.insert(*m, ci);
        }
        let members: Vec<FnRef> = c.members.iter().filter_map(|k| fref(*k)).collect();
        for a in &members {
            for b in &members {
                rep.clustered.insert(((a.module, a.line), (b.module, b.line)));
            }
        }
        let mut g = group(map, members, churn);
        g.exact = c.exact;
        g.similarity = c.min_sim;
        rep.clusters.push(g);
    }
    rep.clusters
        .sort_by(|a, b| b.score.cmp(&a.score).then(first_line(a).cmp(&first_line(b))));

    // Repeated statement windows across different functions.
    let mut by_hash: BTreeMap<u64, Vec<(usize, usize, usize)>> = BTreeMap::new();
    for (k, (_, f)) in fns.iter().enumerate() {
        for w in &f.windows {
            by_hash.entry(w.hash).or_default().push((k, w.start, w.end));
        }
    }
    let mut by_set: BTreeMap<Vec<usize>, BTreeMap<usize, (usize, usize)>> = BTreeMap::new();
    for hits in by_hash.values() {
        let set: BTreeSet<usize> = hits.iter().map(|h| h.0).collect();
        if set.len() < 2 {
            continue;
        }
        let clusters: BTreeSet<Option<&usize>> = set.iter().map(|k| cluster_of.get(k)).collect();
        if clusters.len() == 1 && clusters.iter().all(Option::is_some) {
            continue;
        }
        let key: Vec<usize> = set.into_iter().collect();
        let ranges = by_set.entry(key).or_default();
        for (k, s, e) in hits {
            let r = ranges.entry(*k).or_insert((*s, *e));
            r.0 = r.0.min(*s);
            r.1 = r.1.max(*e);
        }
    }
    for (_, ranges) in by_set {
        let members: Vec<FnRef> = ranges
            .iter()
            .filter_map(|(k, (s, e))| {
                let mut r = fref(*k)?;
                r.line = *s;
                r.end = *e;
                Some(r)
            })
            .collect();
        rep.blocks.push(group(map, members, churn));
    }
    rep.blocks
        .sort_by(|a, b| b.score.cmp(&a.score).then(first_line(a).cmp(&first_line(b))));

    unused(map, &mut rep);
    rep
}

fn unused(map: &Map, rep: &mut Report) {
    // identifier -> crates naming it, and total occurrences
    let mut crates_of: HashMap<&str, BTreeSet<usize>> = HashMap::new();
    let mut total: HashMap<&str, u64> = HashMap::new();
    for (i, f) in map.facts.iter().enumerate() {
        let Some(m) = map.mods.get(i) else { continue };
        for (id, n) in &f.idents {
            crates_of.entry(id.as_str()).or_default().insert(m.krate);
            *total.entry(id.as_str()).or_insert(0) += u64::from(*n);
        }
    }
    let mut defs: HashMap<&str, u64> = HashMap::new();
    for f in &map.facts {
        for x in &f.fns {
            *defs.entry(x.name.as_str()).or_insert(0) += 1;
        }
    }
    for (i, f) in map.facts.iter().enumerate() {
        let Some(m) = map.mods.get(i) else { continue };
        if !map.product_module(i) {
            continue;
        }
        let library = m.root.ends_with("src/lib.rs") && map.crates.get(m.krate).is_some_and(|c| c.product);
        if library {
            for p in &f.pub_items {
                let outside = crates_of
                    .get(p.name.as_str())
                    .is_some_and(|s| s.iter().any(|c| *c != m.krate));
                if !outside {
                    rep.unused_pub.push((i, p.name.clone(), p.kind, p.line));
                }
            }
        }
        for x in &f.fns {
            if x.in_test || x.trait_item || x.entry {
                continue;
            }
            let uses = total.get(x.name.as_str()).copied().unwrap_or(0);
            let d = defs.get(x.name.as_str()).copied().unwrap_or(1);
            if uses <= d {
                rep.unreferenced.push((i, x.qual.clone(), x.line));
            }
        }
    }
}

fn where_(map: &Map, r: &FnRef) -> String {
    let rel = map.mods.get(r.module).map(|m| m.rel.as_str()).unwrap_or("");
    format!("`{}` `{rel}:{}-{}`", r.qual, r.line, r.end)
}

pub fn render_md(map: &Map, rep: &Report, pairs: &[Pair]) -> String {
    let mut md = String::new();
    let _ = writeln!(
        md,
        "\n## Near-duplicate functions (`--dupes`)\n\nNon-test functions of 40+ normalised tokens or 8+ statements whose bodies match \
         (identifiers as one placeholder, literals as their kind, layout ignored) or share 80 % or more of their 8-token shingles. \
         Duplicated lines = all members' lines minus the longest; churn = mean commits touching their files in the last 60 days; lookup tables (one `match` of constants) left out; \
         score = duplicated lines × (1 + churn). {} clusters; the top 40:\n",
        rep.clusters.len()
    );
    let _ = writeln!(
        md,
        "| # | Score | Dup lines | Churn | Match | Members |\n|---:|---:|---:|---:|---|---|"
    );
    for (n, g) in rep.clusters.iter().take(40).enumerate() {
        let members: Vec<String> = g.members.iter().map(|m| where_(map, m)).collect();
        let _ = writeln!(
            md,
            "| {} | {} | {} | {} | {} | {} |",
            n + 1,
            g.score,
            g.dup_lines,
            g.churn,
            if g.exact {
                "exact".to_string()
            } else {
                format!("≥ {:.2}", g.similarity)
            },
            members.join("<br>")
        );
    }
    let _ = writeln!(
        md,
        "\n## Repeated statement blocks\n\nRuns of 8 consecutive statements (40+ tokens) that normalise alike in different functions not already in one cluster; \
         overlapping runs merged. {} groups; the top 30:\n",
        rep.blocks.len()
    );
    let _ = writeln!(
        md,
        "| # | Score | Dup lines | Churn | Functions (block lines) |\n|---:|---:|---:|---:|---|"
    );
    for (n, g) in rep.blocks.iter().take(30).enumerate() {
        let members: Vec<String> = g.members.iter().take(8).map(|m| where_(map, m)).collect();
        let more = g.members.len().saturating_sub(8);
        let _ = writeln!(
            md,
            "| {} | {} | {} | {} | {}{} |",
            n + 1,
            g.score,
            g.dup_lines,
            g.churn,
            members.join("<br>"),
            if more > 0 {
                format!("<br>… and {more} more")
            } else {
                String::new()
            }
        );
    }
    md.push_str(&super::purpose::render_md(map, pairs));
    let _ = writeln!(
        md,
        "\n## Public items no other crate names ({})\n\nTop-level `pub` items of library crates whose name appears in no file of another crate \
         (candidates for `pub(crate)` or removal; best effort: a name shared with another item hides it).\n",
        rep.unused_pub.len()
    );
    let mut per_crate: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (i, name, kind, line) in &rep.unused_pub {
        if let Some(m) = map.mods.get(*i) {
            let c = map
                .crates
                .get(m.krate)
                .map(|c| c.name.clone())
                .unwrap_or_default();
            per_crate
                .entry(c)
                .or_default()
                .push(format!("`{name}` ({kind}, {}:{line})", m.rel));
        }
    }
    let _ = writeln!(md, "| Crate | Count | Items (first 15) |\n|---|---:|---|");
    for (c, items) in &per_crate {
        let _ = writeln!(
            md,
            "| `{c}` | {} | {} |",
            items.len(),
            md_cell(&items.iter().take(15).cloned().collect::<Vec<_>>().join(", "))
        );
    }
    let _ = writeln!(
        md,
        "\n## Functions nothing names ({})\n\nNon-test free functions and inherent methods whose name occurs nowhere else in the workspace \
         (trait methods, `main`, `#[test]` and exported functions left out). Likely dead code; a call through a macro that builds the \
         name would hide from this search.\n",
        rep.unreferenced.len()
    );
    for (i, q, line) in &rep.unreferenced {
        let rel = map.mods.get(*i).map(|m| m.rel.as_str()).unwrap_or("");
        let _ = writeln!(md, "- `{q}` `{rel}:{line}`");
    }
    md
}

fn fn_json(map: &Map, r: &FnRef) -> Value {
    json!({"module": map.mods.get(r.module).map(|m| m.rel.clone()), "fn": r.qual,
           "line": r.line, "end": r.end})
}

pub fn render_json(map: &Map, rep: &Report, pairs: &[Pair]) -> Value {
    let groups = |gs: &[Group]| -> Vec<Value> {
        gs.iter()
            .map(|g| {
                json!({"score": g.score, "dup_lines": g.dup_lines, "churn": g.churn,
                       "exact": g.exact, "similarity": g.similarity,
                       "members": g.members.iter().map(|m| fn_json(map, m)).collect::<Vec<_>>()})
            })
            .collect()
    };
    json!({
        "churn_days": 60,
        "clusters": groups(&rep.clusters),
        "blocks": groups(&rep.blocks),
        "same_purpose": super::purpose::render_json(map, pairs),
        "unused_pub": rep.unused_pub.iter().map(|(i, n, k, l)| json!({
            "module": map.mods.get(*i).map(|m| m.rel.clone()), "name": n, "kind": k, "line": l})).collect::<Vec<_>>(),
        "unreferenced_fns": rep.unreferenced.iter().map(|(i, q, l)| json!({
            "module": map.mods.get(*i).map(|m| m.rel.clone()), "fn": q, "line": l})).collect::<Vec<_>>(),
    })
}

fn first_line(g: &Group) -> (usize, usize) {
    g.members.first().map_or((0, 0), |m| (m.module, m.line))
}
