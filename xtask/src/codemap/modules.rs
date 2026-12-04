//! The workspace's crates and module files, found from the source text alone: each target's
//! root file, its `mod` declarations (`#[path]` and `#[cfg(test)]` included), every module's
//! `//!` first line and Role line; and the module-doc gate of `cargo xtask ci`.
//! Role: find module (map)

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::vocab::{self, Vocab};

/// The allowlist of the modules that had no `//!` first line or no Role line when the gate came.
pub const ALLOWLIST: &str = "xtask/map-undocumented.txt";

#[derive(Debug, Clone)]
pub struct Crate {
    pub name: String,
    /// Repository-relative folder.
    pub dir: String,
    pub layer: String,
    /// Library or binary of the workspace's published code (not xtask).
    pub product: bool,
}

#[derive(Debug, Clone)]
pub struct Module {
    pub krate: usize,
    /// Repository-relative path, `/`-separated.
    pub rel: String,
    /// Module path inside its target (`a::b`; empty for the root).
    pub modpath: String,
    /// The target root it was reached from (a repository-relative path).
    pub root: String,
    pub test: bool,
    /// Reached by no `mod` declaration from a target root.
    pub orphan: bool,
    /// Non-blank lines.
    pub lines: Vec<bool>,
    pub doc: Option<String>,
    pub role: Option<String>,
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

fn package_name(manifest: &str) -> Option<String> {
    let mut in_package = false;
    for line in manifest.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_package = t == "[package]";
            continue;
        }
        if in_package
            && let Some(v) = t.strip_prefix("name")
            && let Some(v) = v.trim_start().strip_prefix('=')
        {
            return Some(v.trim().trim_matches('"').to_string());
        }
    }
    None
}

fn layer_of(name: &str) -> String {
    match crate::layers::classify(name) {
        Some(crate::layers::Class::Layer(n)) => format!("L{n}"),
        Some(crate::layers::Class::Foundation) => "below L0".into(),
        Some(crate::layers::Class::Exempt) => "tooling".into(),
        None => "unregistered".into(),
    }
}

/// The workspace crates (`crates/*`, `apps/*`, `xtask`), sorted by folder.
pub fn crates(root: &Path) -> Vec<Crate> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for parent in ["crates", "apps"] {
        if let Ok(rd) = std::fs::read_dir(root.join(parent)) {
            dirs.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
    }
    dirs.push(root.join("xtask"));
    dirs.sort();
    dirs.into_iter()
        .filter_map(|d| {
            let manifest = std::fs::read_to_string(d.join("Cargo.toml")).ok()?;
            let name = package_name(&manifest)?;
            Some(Crate {
                layer: layer_of(&name),
                product: name != "xtask",
                dir: rel(root, &d),
                name,
            })
        })
        .collect()
}

/// A crate's target roots: (file, is test code).
fn target_roots(dir: &Path) -> Vec<(PathBuf, bool)> {
    let mut out = Vec::new();
    for f in ["src/lib.rs", "src/main.rs", "build.rs"] {
        let p = dir.join(f);
        if p.is_file() {
            out.push((p, false));
        }
    }
    for (sub, test) in [
        ("src/bin", false),
        ("tests", true),
        ("benches", true),
        ("examples", true),
    ] {
        let Ok(rd) = std::fs::read_dir(dir.join(sub)) else {
            continue;
        };
        let mut found: Vec<PathBuf> = rd
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.is_file() && p.extension().is_some_and(|x| x == "rs") {
                    Some(p)
                } else if p.join("main.rs").is_file() {
                    Some(p.join("main.rs"))
                } else {
                    None
                }
            })
            .collect();
        found.sort();
        out.extend(found.into_iter().map(|p| (p, test)));
    }
    out
}

/// A `mod name;` declaration at column 0, with its `#[path]` and whether it is `#[cfg(test)]`.
#[derive(Debug, PartialEq, Eq)]
pub struct ModDecl {
    pub name: String,
    pub path: Option<String>,
    pub test: bool,
}

pub fn mod_decls(src: &str) -> Vec<ModDecl> {
    let mut out = Vec::new();
    let mut attrs: Vec<String> = Vec::new();
    for line in src.lines() {
        let t = line.trim_end();
        if t.trim().is_empty() || t.trim_start().starts_with("//") {
            continue;
        }
        if t.starts_with("#[") {
            attrs.push(t.chars().filter(|c| !c.is_whitespace()).collect());
            continue;
        }
        let mut rest = t;
        if let Some(r) = rest.strip_prefix("pub") {
            rest = r;
            if rest.starts_with('(') {
                rest = rest.split_once(')').map(|(_, r)| r).unwrap_or("");
            }
            rest = rest.trim_start();
        }
        if let Some(r) = rest.strip_prefix("mod ")
            && let Some(name) = r.trim().strip_suffix(';')
            && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            let name = name.strip_prefix("r#").unwrap_or(name).to_string();
            let test = attrs
                .iter()
                .any(|a| a == "#[cfg(test)]" || a.starts_with("#[cfg(all(test"));
            let path = attrs.iter().find_map(|a| {
                a.strip_prefix("#[path=")
                    .and_then(|p| p.strip_suffix(']'))
                    .map(|p| p.trim_matches('"').to_string())
            });
            out.push(ModDecl { name, path, test });
        }
        attrs.clear();
    }
    out
}

/// The first non-empty line of a file's `//!` (or `#![doc = "…"]`) doc, and its `Role:` line.
pub fn header(src: &str) -> (Option<String>, Option<String>) {
    let mut doc = None;
    let mut role = None;
    let mut depth: i32 = 0;
    for line in src.lines() {
        let t = line.trim();
        if depth > 0 {
            depth += bracket_balance(t);
            continue;
        }
        if t.is_empty() || (t.starts_with("//") && !t.starts_with("///") && !t.starts_with("//!")) {
            continue;
        }
        if let Some(d) = t.strip_prefix("//!") {
            let d = d.trim();
            if let Some(r) = d.strip_prefix("Role:") {
                role.get_or_insert_with(|| r.trim().to_string());
            } else if !d.is_empty() && doc.is_none() {
                doc = Some(d.to_string());
            }
            continue;
        }
        if let Some(a) = t.strip_prefix("#![") {
            if doc.is_none()
                && let Some(v) = a.strip_prefix("doc")
            {
                let v = v.trim_start_matches([' ', '=']).trim_end_matches(']');
                doc = Some(if v.starts_with('"') {
                    v.trim_matches('"').trim().to_string()
                } else {
                    "(doc from an included file)".to_string()
                });
            }
            depth = bracket_balance(t);
            continue;
        }
        break;
    }
    (doc.filter(|d| !d.is_empty()), role)
}

fn bracket_balance(t: &str) -> i32 {
    t.chars()
        .map(|c| match c {
            '[' => 1,
            ']' => -1,
            _ => 0,
        })
        .sum()
}

fn walk_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name();
        if p.is_dir() {
            if name != "target" && name != "node_modules" && !name.to_string_lossy().starts_with('.') {
                walk_rs(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Every Rust file of every crate, reached from its target roots or orphaned, sorted by path.
pub fn modules(root: &Path, crates: &[Crate]) -> Vec<Module> {
    let mut found: BTreeMap<String, Module> = BTreeMap::new();
    for (ci, c) in crates.iter().enumerate() {
        let dir = root.join(&c.dir);
        for (file, test) in target_roots(&dir) {
            let root_rel = rel(root, &file);
            let mut stack = vec![(file, String::new(), test, true)];
            while let Some((file, modpath, test, is_root)) = stack.pop() {
                let key = rel(root, &file);
                if found.contains_key(&key) {
                    continue;
                }
                let Ok(src) = std::fs::read_to_string(&file) else {
                    continue;
                };
                let here = file.parent().map(Path::to_path_buf).unwrap_or_default();
                let mod_rs = file.file_name().is_some_and(|n| n == "mod.rs");
                let child_dir = if is_root || mod_rs {
                    here.clone()
                } else {
                    let stem = file
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default();
                    here.join(stem)
                };
                for d in mod_decls(&src) {
                    let target = match &d.path {
                        Some(p) => Some(here.join(p)),
                        None => {
                            let a = child_dir.join(format!("{}.rs", d.name));
                            let b = child_dir.join(&d.name).join("mod.rs");
                            if a.is_file() {
                                Some(a)
                            } else if b.is_file() {
                                Some(b)
                            } else {
                                None
                            }
                        }
                    };
                    if let Some(t) = target.filter(|t| t.is_file()) {
                        let mp = if modpath.is_empty() {
                            d.name.clone()
                        } else {
                            format!("{modpath}::{}", d.name)
                        };
                        stack.push((t, mp, test || d.test, false));
                    }
                }
                let (doc, role) = header(&src);
                found.insert(
                    key.clone(),
                    Module {
                        krate: ci,
                        rel: key,
                        modpath,
                        root: root_rel.clone(),
                        test,
                        orphan: false,
                        lines: src.lines().map(|l| !l.trim().is_empty()).collect(),
                        doc,
                        role,
                    },
                );
            }
        }
        let mut all = Vec::new();
        walk_rs(&dir, &mut all);
        for file in all {
            let key = rel(root, &file);
            if found.contains_key(&key) {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(&file) else {
                continue;
            };
            let lower = key.to_lowercase();
            let test = lower.contains("/tests/")
                || lower.contains("/benches/")
                || lower.contains("/examples/")
                || lower.contains("test");
            let (doc, role) = header(&src);
            found.insert(
                key.clone(),
                Module {
                    krate: ci,
                    rel: key,
                    modpath: String::new(),
                    root: String::new(),
                    test,
                    orphan: true,
                    lines: src.lines().map(|l| !l.trim().is_empty()).collect(),
                    doc,
                    role,
                },
            );
        }
    }
    found.into_values().collect()
}

/// Whether a module is held to the module-doc rule: reached, not test code.
pub fn checked(m: &Module) -> bool {
    !m.test && !m.orphan
}

/// What the allowlist says about a module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Allowed {
    NoDoc,
    NoRole,
}

pub fn parse_allowlist(text: &str) -> Result<BTreeMap<String, Allowed>, String> {
    let mut out = BTreeMap::new();
    for (n, line) in text.lines().enumerate() {
        let t = line.split('#').next().unwrap_or("").trim();
        if t.is_empty() {
            continue;
        }
        let (kind, path) = t
            .split_once(char::is_whitespace)
            .ok_or_else(|| format!("{ALLOWLIST}:{}: expected `no-doc PATH` or `no-role PATH`", n + 1))?;
        let kind = match kind {
            "no-doc" => Allowed::NoDoc,
            "no-role" => Allowed::NoRole,
            other => {
                return Err(format!(
                    "{ALLOWLIST}:{}: unknown kind `{other}` (no-doc or no-role)",
                    n + 1
                ));
            }
        };
        out.insert(path.trim().to_string(), kind);
    }
    Ok(out)
}

/// The allowlist text for today's tree: every checked module without a `//!` line or a valid
/// Role line.
pub fn allowlist_text(mods: &[Module], vocab: &Vocab) -> String {
    let mut out = String::from(
        "# Modules that had no `//!` first line (no-doc) or no valid `Role:` line (no-role) when the\n\
         # module-doc gate came (2026-12-03). `cargo xtask module-docs` fails on a module missing from\n\
         # this list and on an entry that no longer applies. Shrink it; never add to it by hand.\n",
    );
    for m in mods.iter().filter(|m| checked(m)) {
        let role_ok = m.role.as_deref().is_some_and(|r| vocab.parse_role(r).is_ok());
        if m.doc.is_none() {
            out.push_str(&format!("no-doc {}\n", m.rel));
        } else if !role_ok {
            out.push_str(&format!("no-role {}\n", m.rel));
        }
    }
    out
}

/// The problems of the module-doc rule (AGENTS.md §7).
pub fn check(
    mods: &[Module],
    vocab: &Vocab,
    allow: &BTreeMap<String, Allowed>,
    fn_roles: &[(String, usize, String)],
) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    for m in mods.iter().filter(|m| checked(m)) {
        seen.insert(m.rel.clone());
        let role = m.role.as_deref().map(|r| vocab.parse_role(r));
        if let Some(Err(errs)) = &role {
            for e in errs {
                problems.push(format!("{}: Role line: {e}", m.rel));
            }
        }
        let has_doc = m.doc.is_some();
        let role_ok = matches!(role, Some(Ok(_)));
        match (has_doc, role_ok, allow.get(&m.rel)) {
            (true, true, None) | (false, _, Some(Allowed::NoDoc)) | (true, false, Some(Allowed::NoRole)) => {}
            (true, true, Some(_)) => problems.push(format!(
                "{}: it has its `//!` line and Role line now: remove its entry from {ALLOWLIST}",
                m.rel
            )),
            (false, _, None) => problems.push(format!(
                "{}: a new module starts with a `//!` line saying its role, and a `//! Role: <verb> <noun> [(<qualifier>)]` line ({})",
                m.rel,
                vocab::FILE
            )),
            (false, _, Some(Allowed::NoRole)) => problems.push(format!(
                "{}: listed as no-role in {ALLOWLIST} but it lost its `//!` first line",
                m.rel
            )),
            (true, false, None) => problems.push(format!(
                "{}: add a `//! Role: <verb> <noun> [(<qualifier>)]` line, words from {}",
                m.rel,
                vocab::FILE
            )),
            (true, false, Some(Allowed::NoDoc)) => problems.push(format!(
                "{}: it has a `//!` first line now: change its entry in {ALLOWLIST} to `no-role` (or add a Role line and remove it)",
                m.rel
            )),
        }
    }
    for path in allow.keys() {
        if !seen.contains(path) {
            problems.push(format!(
                "{ALLOWLIST}: `{path}` is not a non-test module any more: remove its entry"
            ));
        }
    }
    for (file, line, role) in fn_roles {
        if let Err(errs) = vocab.parse_role(role) {
            for e in errs {
                problems.push(format!("{file}:{line}: Role line: {e}"));
            }
        }
    }
    problems
}

/// `/// Role:` lines of a file's items: (line, role text). Only a line in the Role grammar's
/// characters (lower-case words, hyphens, parentheses, commas) is a tag; other `Role:` prose (a
/// security role's doc) is not.
pub fn item_roles(src: &str) -> Vec<(usize, String)> {
    src.lines()
        .enumerate()
        .filter_map(|(i, l)| {
            l.trim()
                .strip_prefix("/// Role:")
                .map(str::trim)
                .filter(|r| is_role_tag(r))
                .map(|r| (i + 1, r.to_string()))
        })
        .collect()
}

/// Whether an item's `Role:` text is written in the Role grammar's characters.
pub fn is_role_tag(r: &str) -> bool {
    !r.is_empty()
        && r.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || " -(),".contains(c))
}

/// `cargo xtask module-docs [--list]`.
pub fn cmd(args: &[String]) -> Result<(), String> {
    let root = crate::root();
    let vocab = vocab::load(&root)?;
    let crates = crates(&root);
    let mods = modules(&root, &crates);
    if args.iter().any(|a| a == "--list") {
        print!("{}", allowlist_text(&mods, &vocab));
        return Ok(());
    }
    if let Some(a) = args.first() {
        return Err(format!("module-docs: unknown argument `{a}` (expected --list)"));
    }
    let allow_text =
        std::fs::read_to_string(root.join(ALLOWLIST)).map_err(|e| format!("cannot read {ALLOWLIST}: {e}"))?;
    let allow = parse_allowlist(&allow_text)?;
    let mut fn_roles = Vec::new();
    for m in mods.iter().filter(|m| checked(m)) {
        if let Ok(src) = std::fs::read_to_string(root.join(&m.rel)) {
            for (line, r) in item_roles(&src) {
                fn_roles.push((m.rel.clone(), line, r));
            }
        }
    }
    let problems = check(&mods, &vocab, &allow, &fn_roles);
    if problems.is_empty() {
        let documented = mods
            .iter()
            .filter(|m| checked(m) && !allow.contains_key(&m.rel))
            .count();
        println!(
            "module-docs: ok ({documented} modules with a role line, {} on the allowlist)",
            allow.len()
        );
        Ok(())
    } else {
        Err(format!(
            "module-docs: {} problem(s):\n  {}",
            problems.len(),
            problems.join("\n  ")
        ))
    }
}
