use quote::ToTokens;

use super::norm::{Opts, Shape, cluster, normalise, normalised_text};

fn body(src: &str) -> proc_macro2::TokenStream {
    let f: syn::ItemFn = syn::parse_str(src).unwrap();
    f.block.to_token_stream()
}

fn shape(src: &str) -> Shape {
    let f: syn::ItemFn = syn::parse_str(src).unwrap();
    Shape {
        tokens: normalise(f.block.to_token_stream()),
        stmts: super::scan::count_stmts(&f.block),
    }
}

#[test]
fn renamed_identifiers_other_literals_and_layout_normalise_alike() {
    let a = body("fn a(x: i32) -> i32 { let y = x + 1; y * 2 }");
    let b = body("fn b(foo: i32) -> i32 {\n    let bar =\n        foo + 7;\n    // note\n    bar * 30\n}");
    assert_eq!(normalised_text(a), normalised_text(b));
}

#[test]
fn another_operator_or_literal_kind_normalises_differently() {
    let base = normalised_text(body("fn a(x: i32) -> i32 { let y = x + 1; y * 2 }"));
    let op = normalised_text(body("fn a(x: i32) -> i32 { let y = x - 1; y * 2 }"));
    let kind = normalised_text(body("fn a(x: i32) -> i32 { let y = x + \"1\"; y * 2 }"));
    assert_ne!(base, op);
    assert_ne!(base, kind);
}

const LONG_A: &str = "fn a(v: &[i32]) -> i32 {
    let mut total = 0;
    let mut count = 0;
    for x in v { total += x; count += 1; }
    if count == 0 { return 0; }
    let avg = total / count;
    let mut above = 0;
    for x in v { if *x > avg { above += 1; } }
    let ratio = above * 100 / count;
    println!(\"{ratio}\");
    ratio
}";

/// LONG_A with other names, one changed literal and one extra statement.
const LONG_B: &str = "fn b(items: &[i32]) -> i32 {
    let mut sum = 0;
    let mut n = 0;
    for it in items { sum += it; n += 1; }
    if n == 0 { return 0; }
    let mean = sum / n;
    let mut high = 0;
    for it in items { if *it > mean { high += 1; } }
    let share = high * 1000 / n;
    println!(\"{share}\");
    let _unused = share;
    share
}";

const OTHER: &str = "fn c(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() { return None; }
    let mut out = String::new();
    for ch in t.chars().rev() { out.push(ch.to_ascii_uppercase()); }
    match out.len() { 0 => None, 1 => Some(out), _ => Some(format!(\"<{out}>\")) }
}";

#[test]
fn near_identical_bodies_cluster_and_others_stay_apart() {
    let shapes = vec![
        shape(LONG_A),
        shape(OTHER),
        shape(LONG_B),
        shape("fn d(x: u8) -> u8 { x + 1 }"),
        shape("fn e(y: u8) -> u8 { y + 1 }"),
    ];
    let opts = Opts {
        min_tokens: 40,
        min_stmts: 8,
        threshold: 0.7,
    };
    let clusters: Vec<Vec<usize>> = cluster(&shapes, &opts).into_iter().map(|c| c.members).collect();
    // The two small copies are below the size threshold.
    assert_eq!(clusters, vec![vec![0, 2]]);
}

const VOCAB: &str = "[verbs]\nformat = [\"display\"]\nparse = []\n[nouns]\nnumber = [\"numbers\"]\ndate = []\n[qualifiers]\nlocale = []\n";

#[test]
fn role_lines_read_synonyms_and_name_the_closest_word() {
    let v = super::vocab::parse(VOCAB).unwrap();
    let r = v.parse_role("display numbers date (locale)").unwrap();
    assert_eq!(r.key(), "format date number");
    assert_eq!(r.qualifiers, vec!["locale".to_string()]);
    let typo = v.parse_role("formatt number").unwrap_err().join(" ");
    assert!(typo.contains("did you mean `format`"), "{typo}");
    let unknown = v.parse_role("format widget").unwrap_err().join(" ");
    assert!(unknown.contains("add it to xtask/vocabulary.toml"), "{unknown}");
    // Prose maps through the same synonyms, inflections included.
    let prose = v.prose_role("Displays numbers as text").unwrap();
    assert_eq!(prose.key(), "format number");
}

fn module(rel: &str, doc: bool, role: Option<&str>) -> super::modules::Module {
    super::modules::Module {
        krate: 0,
        rel: rel.into(),
        modpath: String::new(),
        root: String::new(),
        test: false,
        orphan: false,
        lines: Vec::new(),
        doc: doc.then(|| "What it does.".to_string()),
        role: role.map(str::to_string),
    }
}

#[test]
fn the_gate_fails_on_new_undocumented_modules_and_stale_entries_only() {
    let v = super::vocab::parse(VOCAB).unwrap();
    let mods = vec![
        module("ok.rs", true, Some("format number")),
        module("new_bare.rs", false, None),
        module("old_bare.rs", false, None),
        module("gained_doc.rs", true, None),
        module("done.rs", true, Some("parse date")),
        module("bad_word.rs", true, Some("format widget")),
    ];
    let allow = super::modules::parse_allowlist(
        "# comment\nno-doc old_bare.rs\nno-doc gained_doc.rs\nno-role done.rs\nno-role gone.rs\nno-role bad_word.rs\n",
    )
    .unwrap();
    let problems = super::modules::check(&mods, &v, &allow, &[]).join("\n");
    for named in [
        "new_bare.rs",
        "gained_doc.rs",
        "done.rs",
        "gone.rs",
        "bad_word.rs",
    ] {
        assert!(problems.contains(named), "{named} not reported:\n{problems}");
    }
    for fine in ["ok.rs", "old_bare.rs"] {
        assert!(!problems.contains(fine), "{fine} reported:\n{problems}");
    }
}

#[test]
fn mod_declarations_and_headers_are_read_from_the_text() {
    let src = "#![forbid(\n    unsafe_code\n)]\n// licence\n//! Reads things.\n//!\n//! Role: parse date\n\n#[cfg(test)]\n#[path = \"x_tests.rs\"]\nmod tests;\npub(crate) mod inner;\n    mod indented;\n";
    let (doc, role) = super::modules::header(src);
    assert_eq!(doc.as_deref(), Some("Reads things."));
    assert_eq!(role.as_deref(), Some("parse date"));
    let decls = super::modules::mod_decls(src);
    let names: Vec<(&str, bool, Option<&str>)> = decls
        .iter()
        .map(|d| (d.name.as_str(), d.test, d.path.as_deref()))
        .collect();
    assert_eq!(
        names,
        vec![("tests", true, Some("x_tests.rs")), ("inner", false, None)]
    );
}
