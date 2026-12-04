//! `cargo xtask map [--out DIR] [--dupes]`: a map of the workspace's code, written to
//! `target/code-map.md` and `target/code-map.json` (derived data, never committed).
//! Role: map rust-source (map)
//!
//! Per crate (with its layer from [`crate::layers`]): non-blank lines of code and of tests,
//! modules, public items. Per module: its role (the first line of its `//!` doc and its `Role:`
//! line), lines, public functions and types, the engine commands whose `run` lives there (from
//! the `COMMANDS` table of `crates/engine/src/commands.rs`, following one-call wrappers), and its
//! fan-in and fan-out inside its crate (from `use crate::…` and `crate::`/`super::`/`self::`
//! paths, best effort). Findings: modules without a `//!` doc, orphan files, the 20 hubs, the 30
//! longest and the 30 most deeply nested functions. The output is deterministic: no date, no git
//! history, sorted.
//!
//! `--dupes` adds what depends on git history and is only a planning aid
//! ([`dupes`], [`purpose`]): near-duplicate functions and repeated statement blocks ranked by
//! duplicated lines times recent churn, "same purpose, different code" pairs, public items no
//! other crate names and functions nothing names.

mod dupes;
pub mod modules;
mod norm;
mod purpose;
mod scan;
#[cfg(test)]
mod tests;
mod vocab;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use modules::{Crate, Module};
use scan::FileFacts;
use serde_json::{Value, json};

/// Everything the map knows, shared by the renderers and `--dupes`.
pub struct Map {
    pub crates: Vec<Crate>,
    pub mods: Vec<Module>,
    pub facts: Vec<FileFacts>,
    pub vocab: vocab::Vocab,
    /// Command ids per module index.
    pub commands: BTreeMap<usize, Vec<String>>,
    /// Commands whose `run` could not be placed.
    pub unplaced: Vec<String>,
    /// Distinct module edges (from, to), inside a crate, non-test code.
    pub edges: BTreeSet<(usize, usize)>,
}

impl Map {
    pub fn code_lines(&self, i: usize) -> (usize, usize) {
        let (Some(m), Some(f)) = (self.mods.get(i), self.facts.get(i)) else {
            return (0, 0);
        };
        let total = m.lines.iter().filter(|b| **b).count();
        if m.test {
            return (0, total);
        }
        let mut test_lines = BTreeSet::new();
        for (a, b) in &f.test_ranges {
            for l in *a..=*b {
                if m.lines.get(l.wrapping_sub(1)).copied().unwrap_or(false) {
                    test_lines.insert(l);
                }
            }
        }
        (total - test_lines.len().min(total), test_lines.len())
    }

    pub fn product_module(&self, i: usize) -> bool {
        self.mods.get(i).is_some_and(modules::checked)
    }
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let root = crate::root();
    let mut out_dir = root.join("target");
    let mut with_dupes = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dupes" => with_dupes = true,
            "--out" => {
                out_dir = PathBuf::from(it.next().ok_or("map: --out needs a folder")?);
            }
            other => {
                return Err(format!(
                    "map: unknown argument `{other}` (expected --out DIR, --dupes)"
                ));
            }
        }
    }
    let t0 = Instant::now();
    let map = build(&root, with_dupes)?;
    let t_scan = t0.elapsed();
    let mut md = render_md(&map);
    let mut js = render_json(&map);
    if with_dupes {
        let t1 = Instant::now();
        let churn = dupes::churn(&root, 60);
        let report = dupes::report(&map, &churn);
        let pairs = purpose::pairs(&map, &report, 50);
        md.push_str(&dupes::render_md(&map, &report, &pairs));
        if let Value::Object(o) = &mut js {
            o.insert("dupes".into(), dupes::render_json(&map, &report, &pairs));
        }
        println!("map: dupes in {:.1} s", t1.elapsed().as_secs_f64());
    }
    std::fs::create_dir_all(&out_dir)
        .map_err(|e| format!("map: cannot create {}: {e}", out_dir.display()))?;
    let md_path = out_dir.join("code-map.md");
    let js_path = out_dir.join("code-map.json");
    std::fs::write(&md_path, md).map_err(|e| format!("map: {}: {e}", md_path.display()))?;
    let js_text = serde_json::to_string_pretty(&js).map_err(|e| format!("map: json: {e}"))?;
    std::fs::write(&js_path, js_text).map_err(|e| format!("map: {}: {e}", js_path.display()))?;
    println!(
        "map: {} crates, {} modules read in {:.1} s; wrote {} and {} ({:.1} s in all)",
        map.crates.len(),
        map.mods.len(),
        t_scan.as_secs_f64(),
        md_path.display(),
        js_path.display(),
        t0.elapsed().as_secs_f64()
    );
    Ok(())
}

/// Reads and parses every module (in parallel), then places the commands and the edges.
pub fn build(root: &Path, deep: bool) -> Result<Map, String> {
    let vocab = vocab::load(root)?;
    let crates = modules::crates(root);
    let mods = modules::modules(root, &crates);
    let facts = scan_all(root, &mods, deep);
    let mut map = Map {
        crates,
        mods,
        facts,
        vocab,
        commands: BTreeMap::new(),
        unplaced: Vec::new(),
        edges: BTreeSet::new(),
    };
    place_commands(&mut map);
    map.edges = edges(&map);
    Ok(map)
}

fn scan_all(root: &Path, mods: &[Module], deep: bool) -> Vec<FileFacts> {
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8);
    let mut slots: Vec<Option<FileFacts>> = (0..mods.len()).map(|_| None).collect();
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|w| {
                s.spawn(move || {
                    let mut out = Vec::new();
                    for (i, m) in mods.iter().enumerate().skip(w).step_by(workers) {
                        let facts = match std::fs::read_to_string(root.join(&m.rel)) {
                            Ok(src) => scan::scan(&src, m.test, deep),
                            Err(e) => FileFacts {
                                parse_error: Some(format!("read: {e}")),
                                ..FileFacts::default()
                            },
                        };
                        out.push((i, facts));
                    }
                    out
                })
            })
            .collect();
        for h in handles {
            if let Ok(v) = h.join() {
                for (i, f) in v {
                    if let Some(slot) = slots.get_mut(i) {
                        *slot = Some(f);
                    }
                }
            }
        }
    });
    slots
        .into_iter()
        .map(|f| {
            f.unwrap_or_else(|| FileFacts {
                parse_error: Some("worker failed".into()),
                ..FileFacts::default()
            })
        })
        .collect()
}

/// Module index by (target root, module path), for the modules reached from a root.
fn index(map: &Map) -> HashMap<(&str, &str), usize> {
    map.mods
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.orphan)
        .map(|(i, m)| ((m.root.as_str(), m.modpath.as_str()), i))
        .collect()
}

fn parent(modpath: &str) -> &str {
    modpath.rsplit_once("::").map(|(p, _)| p).unwrap_or("")
}

fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.to_string()
    } else {
        format!("{a}::{b}")
    }
}

/// The module a path names from module `from`, and the segments left after it.
fn resolve(
    map: &Map,
    idx: &HashMap<(&str, &str), usize>,
    from: usize,
    segs: &[String],
    hops: usize,
) -> Option<(usize, Vec<String>)> {
    let m = map.mods.get(from)?;
    let f = map.facts.get(from)?;
    let first = segs.first()?;
    let root = m.root.as_str();
    let (base, rest): (String, &[String]) = match first.as_str() {
        "crate" => (String::new(), segs.get(1..)?),
        "self" => (m.modpath.clone(), segs.get(1..)?),
        "super" => {
            let mut base = m.modpath.as_str();
            let mut rest = segs;
            while rest.first().is_some_and(|s| s == "super") {
                base = parent(base);
                rest = rest.get(1..)?;
            }
            (base.to_string(), rest)
        }
        other => {
            if idx.contains_key(&(root, join(&m.modpath, other).as_str())) {
                (m.modpath.clone(), segs)
            } else if let Some((_, full)) = f.use_map.iter().find(|(a, _)| a == other) {
                if hops > 3
                    || full
                        .first()
                        .is_some_and(|s| s != "crate" && s != "super" && s != "self")
                {
                    return None;
                }
                let mut expanded = full.clone();
                expanded.extend(segs.get(1..)?.iter().cloned());
                return resolve(map, idx, from, &expanded, hops + 1);
            } else {
                return None;
            }
        }
    };
    let mut best = idx.get(&(root, base.as_str())).copied().map(|i| (i, 0));
    let mut cur = base;
    for (n, s) in rest.iter().enumerate() {
        cur = join(&cur, s);
        if let Some(i) = idx.get(&(root, cur.as_str())) {
            best = Some((*i, n + 1));
        }
    }
    let (i, used) = best?;
    Some((i, rest.get(used..).unwrap_or(&[]).to_vec()))
}

/// Where the function a command's `run` names lives, following one-call wrappers.
fn place_fn(
    map: &Map,
    idx: &HashMap<(&str, &str), usize>,
    from: usize,
    segs: &[String],
    depth: usize,
) -> Option<usize> {
    let (module, rest) = if segs.len() == 1 {
        let name = segs.first()?;
        let f = map.facts.get(from)?;
        if f.delegates.iter().any(|(n, _)| n == name) {
            (from, segs.to_vec())
        } else if let Some((_, full)) = f.use_map.iter().find(|(a, _)| a == name) {
            resolve(map, idx, from, full, 0)?
        } else {
            let root = map.mods.get(from)?.root.clone();
            let defs: Vec<usize> = (0..map.mods.len())
                .filter(|i| {
                    map.mods.get(*i).is_some_and(|m| m.root == root)
                        && map
                            .facts
                            .get(*i)
                            .is_some_and(|f| f.delegates.iter().any(|(n, _)| n == name))
                })
                .collect();
            match defs.as_slice() {
                [one] => (*one, segs.to_vec()),
                _ => return None,
            }
        }
    } else {
        resolve(map, idx, from, segs, 0)?
    };
    if depth < 3
        && let [name] = rest.as_slice()
        && let Some((_, Some(next))) = map
            .facts
            .get(module)
            .and_then(|f| f.delegates.iter().find(|(n, _)| n == name))
        && let Some(deeper) = place_fn(map, idx, module, next, depth + 1)
    {
        return Some(deeper);
    }
    Some(module)
}

fn place_commands(map: &mut Map) {
    let idx = index(map);
    let mut placed: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    let mut unplaced = Vec::new();
    let engine = map.crates.iter().position(|c| c.name == "bicraft-engine");
    for (i, f) in map.facts.iter().enumerate() {
        if map.mods.get(i).map(|m| Some(m.krate)) != Some(engine) {
            continue;
        }
        for (id, run) in &f.commands {
            match place_fn(map, &idx, i, run, 0) {
                Some(m) => placed.entry(m).or_default().push(id.clone()),
                None => unplaced.push(id.clone()),
            }
        }
    }
    map.commands = placed;
    map.unplaced = unplaced;
}

fn edges(map: &Map) -> BTreeSet<(usize, usize)> {
    let idx = index(map);
    let mut out = BTreeSet::new();
    for (i, f) in map.facts.iter().enumerate() {
        if !map.product_module(i) {
            continue;
        }
        for p in &f.paths {
            if let Some((to, _)) = resolve(map, &idx, i, p, 0)
                && to != i
                && map.product_module(to)
            {
                out.insert((i, to));
            }
        }
    }
    out
}

fn fan(map: &Map) -> (HashMap<usize, usize>, HashMap<usize, usize>) {
    let mut fin = HashMap::new();
    let mut fout = HashMap::new();
    for (a, b) in &map.edges {
        *fout.entry(*a).or_insert(0) += 1;
        *fin.entry(*b).or_insert(0) += 1;
    }
    (fin, fout)
}

fn md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let cut: String = s.chars().take(n.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

/// Top-level public items of a module: (functions, types, others).
fn pub_split(f: &FileFacts) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut fns = Vec::new();
    let mut types = Vec::new();
    let mut other = Vec::new();
    for p in &f.pub_items {
        match p.kind {
            "fn" => fns.push(p.name.clone()),
            "struct" | "enum" | "trait" | "type" | "union" => types.push(p.name.clone()),
            _ => other.push(p.name.clone()),
        }
    }
    fns.extend(f.pub_methods.iter().cloned());
    (fns, types, other)
}

struct CrateStats {
    code: usize,
    tests: usize,
    modules: usize,
    test_modules: usize,
    pub_items: usize,
    commands: usize,
}

fn crate_stats(map: &Map, ci: usize) -> CrateStats {
    let mut s = CrateStats {
        code: 0,
        tests: 0,
        modules: 0,
        test_modules: 0,
        pub_items: 0,
        commands: 0,
    };
    for (i, m) in map.mods.iter().enumerate().filter(|(_, m)| m.krate == ci) {
        if m.orphan {
            continue;
        }
        let (c, t) = map.code_lines(i);
        s.code += c;
        s.tests += t;
        if m.test {
            s.test_modules += 1;
        } else {
            s.modules += 1;
            s.pub_items += map.facts.get(i).map_or(0, |f| f.pub_items.len());
        }
        s.commands += map.commands.get(&i).map_or(0, Vec::len);
    }
    s
}

/// Non-test functions: (module, fact).
pub fn product_fns(map: &Map) -> Vec<(usize, &scan::FnFact)> {
    map.facts
        .iter()
        .enumerate()
        .filter(|(i, _)| map.product_module(*i))
        .flat_map(|(i, f)| f.fns.iter().filter(|x| !x.in_test).map(move |x| (i, x)))
        .collect()
}

fn render_md(map: &Map) -> String {
    let mut md = String::new();
    let (fin, fout) = fan(map);
    let _ = writeln!(md, "# BIcraft code map\n");
    let _ = writeln!(
        md,
        "Generated by `cargo xtask map` (xtask/src/codemap/mod.rs); derived data, not committed. \
         Lines are non-blank lines (comments included); test lines are test files and \
         `#[cfg(test)]`/`#[test]` items. Roles are each module's first `//!` line and its \
         `Role:` line (vocabulary: `xtask/vocabulary.toml`). Fan-in and fan-out count the other \
         modules of the same crate a module names through `use crate::…`, `crate::`, `super::` \
         and `self::` paths (best effort: macros and glob re-exports are not followed).\n"
    );
    let total: (usize, usize) = (0..map.mods.len())
        .filter(|i| map.mods.get(*i).is_some_and(|m| !m.orphan))
        .map(|i| map.code_lines(i))
        .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    let _ = writeln!(
        md,
        "**Workspace**: {} crates, {} module files ({} non-test), {} lines of code and {} of tests, {} engine commands.\n",
        map.crates.len(),
        map.mods.iter().filter(|m| !m.orphan).count(),
        map.mods.iter().filter(|m| modules::checked(m)).count(),
        total.0,
        total.1,
        map.commands.values().map(Vec::len).sum::<usize>() + map.unplaced.len()
    );
    let _ = writeln!(md, "## Crates\n");
    let _ = writeln!(
        md,
        "| Crate | Layer | Code lines | Test lines | Modules | Test modules | Pub items | Commands |\n|---|---|---:|---:|---:|---:|---:|---:|"
    );
    for (ci, c) in map.crates.iter().enumerate() {
        let s = crate_stats(map, ci);
        let _ = writeln!(
            md,
            "| `{}` | {} | {} | {} | {} | {} | {} | {} |",
            c.name, c.layer, s.code, s.tests, s.modules, s.test_modules, s.pub_items, s.commands
        );
    }
    let _ = writeln!(md, "\n## Hubs (top 20 by fan-in + fan-out)\n");
    let _ = writeln!(
        md,
        "| Module | Fan-in | Fan-out | Code lines | Role |\n|---|---:|---:|---:|---|"
    );
    let mut hubs: Vec<(usize, usize, usize)> = (0..map.mods.len())
        .filter(|i| map.product_module(*i))
        .map(|i| {
            (
                i,
                fin.get(&i).copied().unwrap_or(0),
                fout.get(&i).copied().unwrap_or(0),
            )
        })
        .collect();
    hubs.sort_by(|a, b| (b.1 + b.2).cmp(&(a.1 + a.2)).then(a.0.cmp(&b.0)));
    for (i, a, b) in hubs.iter().take(20) {
        if let Some(m) = map.mods.get(*i) {
            let _ = writeln!(
                md,
                "| `{}` | {a} | {b} | {} | {} |",
                m.rel,
                map.code_lines(*i).0,
                md_cell(&short(m.doc.as_deref().unwrap_or(""), 100))
            );
        }
    }
    let fns = product_fns(map);
    let _ = writeln!(md, "\n## Longest functions (top 30, non-test)\n");
    let _ = writeln!(md, "| Function | Where | Lines | Nesting |\n|---|---|---:|---:|");
    let mut by_len: Vec<&(usize, &scan::FnFact)> = fns.iter().collect();
    by_len.sort_by(|a, b| {
        (b.1.end - b.1.line)
            .cmp(&(a.1.end - a.1.line))
            .then(a.0.cmp(&b.0))
            .then(a.1.line.cmp(&b.1.line))
    });
    for (i, f) in by_len.iter().take(30) {
        let rel = map.mods.get(*i).map(|m| m.rel.as_str()).unwrap_or("");
        let _ = writeln!(
            md,
            "| `{}` | `{rel}:{}` | {} | {} |",
            f.qual,
            f.line,
            f.end + 1 - f.line,
            f.depth
        );
    }
    let _ = writeln!(md, "\n## Most deeply nested functions (top 30, non-test)\n");
    let _ = writeln!(md, "| Function | Where | Nesting | Lines |\n|---|---|---:|---:|");
    let mut by_depth = by_len.clone();
    by_depth.sort_by(|a, b| {
        b.1.depth
            .cmp(&a.1.depth)
            .then((b.1.end - b.1.line).cmp(&(a.1.end - a.1.line)))
            .then(a.0.cmp(&b.0))
            .then(a.1.line.cmp(&b.1.line))
    });
    for (i, f) in by_depth.iter().take(30) {
        let rel = map.mods.get(*i).map(|m| m.rel.as_str()).unwrap_or("");
        let _ = writeln!(
            md,
            "| `{}` | `{rel}:{}` | {} | {} |",
            f.qual,
            f.line,
            f.depth,
            f.end + 1 - f.line
        );
    }
    let undocumented: Vec<&Module> = map
        .mods
        .iter()
        .filter(|m| modules::checked(m) && m.doc.is_none())
        .collect();
    let _ = writeln!(
        md,
        "\n## Findings\n\n### Modules without a `//!` doc ({}, non-test)\n",
        undocumented.len()
    );
    for m in &undocumented {
        let _ = writeln!(md, "- `{}`", m.rel);
    }
    let orphans: Vec<&Module> = map.mods.iter().filter(|m| m.orphan).collect();
    let _ = writeln!(
        md,
        "\n### Files no `mod` declaration reaches ({})\n\nIncluded with `include!`, fixtures, or declared inside an inline module (not followed).\n",
        orphans.len()
    );
    for m in &orphans {
        let _ = writeln!(md, "- `{}`", m.rel);
    }
    let unparsed: Vec<(&Module, &str)> = map
        .mods
        .iter()
        .zip(&map.facts)
        .filter_map(|(m, f)| f.parse_error.as_deref().map(|e| (m, e)))
        .collect();
    if !unparsed.is_empty() {
        let _ = writeln!(md, "\n### Files `syn` could not parse ({})\n", unparsed.len());
        for (m, e) in unparsed {
            let _ = writeln!(md, "- `{}`: {}", m.rel, md_cell(&short(e, 120)));
        }
    }
    if !map.unplaced.is_empty() {
        let _ = writeln!(
            md,
            "\n### Commands whose `run` could not be placed ({})\n\n{}",
            map.unplaced.len(),
            map.unplaced
                .iter()
                .map(|c| format!("`{c}`"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let _ = writeln!(md, "\n## Modules\n");
    for (ci, c) in map.crates.iter().enumerate() {
        let _ = writeln!(md, "### `{}` ({})\n", c.name, c.layer);
        let _ = writeln!(
            md,
            "| Module | Role | Code | Tests | Pub fns | Pub types | In | Out | Commands |\n|---|---|---:|---:|---:|---:|---:|---:|---|"
        );
        for (i, m) in map.mods.iter().enumerate() {
            if m.krate != ci || m.orphan {
                continue;
            }
            let (code, tests) = map.code_lines(i);
            let (pf, pt, _) = map.facts.get(i).map(pub_split).unwrap_or_default();
            let mut role = m.doc.clone().unwrap_or_else(|| {
                if m.test {
                    "(tests)".into()
                } else {
                    "**(no `//!` doc)**".into()
                }
            });
            role = short(&role, 110);
            if let Some(r) = &m.role {
                role = format!("{role} *Role: {r}*");
            }
            let cmds = map
                .commands
                .get(&i)
                .map(|v| v.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            let name = m.rel.strip_prefix(&format!("{}/", c.dir)).unwrap_or(&m.rel);
            let _ = writeln!(
                md,
                "| `{name}`{} | {} | {code} | {tests} | {} | {} | {} | {} | {cmds} |",
                if m.test { " (test)" } else { "" },
                md_cell(&role),
                pf.len(),
                pt.len(),
                fin.get(&i).copied().unwrap_or(0),
                fout.get(&i).copied().unwrap_or(0),
            );
        }
        let _ = writeln!(md);
    }
    md
}

fn render_json(map: &Map) -> Value {
    let (fin, fout) = fan(map);
    let crates: Vec<Value> = map
        .crates
        .iter()
        .enumerate()
        .map(|(ci, c)| {
            let s = crate_stats(map, ci);
            json!({"name": c.name, "dir": c.dir, "layer": c.layer, "code_lines": s.code,
                   "test_lines": s.tests, "modules": s.modules, "test_modules": s.test_modules,
                   "pub_items": s.pub_items, "commands": s.commands})
        })
        .collect();
    let modules: Vec<Value> = map
        .mods
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let (code, tests) = map.code_lines(i);
            let (pf, pt, po) = map.facts.get(i).map(pub_split).unwrap_or_default();
            let role = m
                .role
                .as_deref()
                .and_then(|r| map.vocab.parse_role(r).ok())
                .map(|r| r.key());
            json!({"path": m.rel, "crate": map.crates.get(m.krate).map(|c| c.name.clone()),
                   "module": m.modpath, "test": m.test, "orphan": m.orphan,
                   "doc": m.doc, "role_line": m.role, "role": role,
                   "code_lines": code, "test_lines": tests,
                   "pub_fns": pf, "pub_types": pt, "pub_other": po,
                   "fan_in": fin.get(&i).copied().unwrap_or(0),
                   "fan_out": fout.get(&i).copied().unwrap_or(0),
                   "commands": map.commands.get(&i).cloned().unwrap_or_default(),
                   "parse_error": map.facts.get(i).and_then(|f| f.parse_error.clone())})
        })
        .collect();
    let edges: Vec<Value> = map
        .edges
        .iter()
        .filter_map(|(a, b)| Some(json!([map.mods.get(*a)?.rel, map.mods.get(*b)?.rel])))
        .collect();
    let fns: Vec<Value> = product_fns(map)
        .into_iter()
        .map(|(i, f)| {
            json!({"module": map.mods.get(i).map(|m| m.rel.clone()), "fn": f.qual,
                   "line": f.line, "lines": f.end + 1 - f.line, "nesting": f.depth,
                   "statements": f.stmts, "pub": f.is_pub, "signature": f.sig})
        })
        .collect();
    json!({"crates": crates, "modules": modules, "edges": edges, "functions": fns,
           "unplaced_commands": map.unplaced})
}
