//! "Same purpose, different code": pairs of functions or modules that seem to do one job with
//! differently written code, which body hashing misses. Hints to check by reading, not proof.
//! Role: compare function (dupes)
//!
//! Signals, summed into one score:
//! - the same canonical Role (`verb noun…` from `xtask/vocabulary.toml`): 3 when both items carry
//!   a Role line, 1.5 when one does and the other's prose maps to the same role, 1 when both are
//!   mapped from prose (doc line and name words through the synonyms); listed first;
//! - the same normalised signature (parameter and return types, names left out) shared by at
//!   most 8 functions: up to 1;
//! - similar names (snake_case and camelCase split into words, abbreviations expanded, plurals
//!   dropped; IDF-weighted Jaccard of 0.5 or more): the similarity;
//! - similar `///` first lines (TF-IDF cosine of 0.3 or more): 0.8 × cosine; similar module
//!   `//!` lines: 0.3 × cosine;
//! - string literals or distinctive numbers both use and at most 6 functions use: 0.5 each, up
//!   to 1.
//!
//! A pair needs two signals, or the same Role line on both sides. Pairs in one module, pairs
//! already in a near-duplicate cluster and wrappers (one names the other) are left out.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

use serde_json::{Value, json};

use super::dupes::Report;
use super::vocab::{Role, ident_words};
use super::{Map, md_cell, product_fns, short};

const STOP: &[&str] = &[
    "a", "an", "the", "to", "of", "and", "or", "in", "on", "for", "by", "with", "from", "into", "as", "is",
    "are", "be", "it", "its", "at", "that", "this", "when", "one", "all", "each", "every", "new", "get",
    "set", "not", "no", "if", "else", "else", "than", "then", "only", "what", "which", "their", "them",
    "they", "has", "have", "was", "were", "so", "but", "same",
];

const ABBREV: &[(&str, &str)] = &[
    ("fmt", "format"),
    ("num", "number"),
    ("str", "string"),
    ("col", "column"),
    ("idx", "index"),
    ("len", "length"),
    ("val", "value"),
    ("cfg", "config"),
    ("msg", "message"),
    ("buf", "buffer"),
    ("attr", "attribute"),
    ("param", "parameter"),
    ("pos", "position"),
    ("tbl", "table"),
    ("expr", "expression"),
    ("arg", "argument"),
    ("ctx", "context"),
    ("img", "image"),
    ("pct", "percent"),
    ("colour", "color"),
    ("rgb", "color"),
    ("hex", "color"),
    ("dt", "date"),
    ("ts", "timestamp"),
];

fn stem(w: &str) -> String {
    let w = w.to_lowercase();
    let w = ABBREV
        .iter()
        .find(|(a, _)| *a == w)
        .map(|(_, b)| (*b).to_string())
        .unwrap_or(w);
    if w.len() > 4 && w.ends_with("ies") {
        format!("{}y", w.trim_end_matches("ies"))
    } else if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") {
        w.trim_end_matches('s').to_string()
    } else {
        w
    }
}

fn name_words(name: &str) -> BTreeSet<String> {
    ident_words(name)
        .into_iter()
        .filter(|w| w.len() >= 2 && !STOP.contains(&w.as_str()))
        .map(|w| stem(&w))
        .collect()
}

fn text_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.len() >= 3 && !STOP.contains(&w.as_str()) && !w.chars().all(|c| c.is_ascii_digit()))
        .map(|w| stem(&w))
        .collect()
}

/// TF-IDF vectors of a set of texts.
fn tfidf(texts: &[Vec<String>]) -> Vec<BTreeMap<String, f64>> {
    let mut df: HashMap<&str, usize> = HashMap::new();
    for t in texts {
        let set: BTreeSet<&str> = t.iter().map(String::as_str).collect();
        for w in set {
            *df.entry(w).or_insert(0) += 1;
        }
    }
    let n = texts.len().max(1) as f64;
    texts
        .iter()
        .map(|t| {
            let mut v: BTreeMap<String, f64> = BTreeMap::new();
            for w in t {
                *v.entry(w.clone()).or_insert(0.0) += 1.0;
            }
            for (w, x) in v.iter_mut() {
                let d = df.get(w.as_str()).copied().unwrap_or(1) as f64;
                *x *= (n / d).ln() + 1.0;
            }
            v
        })
        .collect()
}

fn cosine(a: &BTreeMap<String, f64>, b: &BTreeMap<String, f64>) -> f64 {
    let dot: f64 = a.iter().map(|(k, x)| x * b.get(k).copied().unwrap_or(0.0)).sum();
    let na: f64 = a.values().map(|x| x * x).sum::<f64>().sqrt();
    let nb: f64 = b.values().map(|x| x * x).sum::<f64>().sqrt();
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na * nb)
    }
}

/// Whether an item is a function or a whole module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Function,
    Module,
}

/// One ranked pair with its evidence.
#[derive(Debug, Clone)]
pub struct Pair {
    pub kind: Kind,
    /// (module, qualified name or empty, line)
    pub a: (usize, String, usize),
    pub b: (usize, String, usize),
    pub score: f64,
    /// Both sides carry the same Role line.
    pub same_role: bool,
    pub evidence: Vec<String>,
}

struct Item {
    module: usize,
    name: String,
    line: usize,
    explicit: Option<Role>,
    derived: Option<Role>,
    sig: Option<String>,
    words: BTreeSet<String>,
    doc: Vec<String>,
    literals: Vec<String>,
    idents: Vec<String>,
}

fn role_signal(a: &Item, b: &Item) -> Option<(f64, String)> {
    match (&a.explicit, &b.explicit, &a.derived, &b.derived) {
        (Some(x), Some(y), _, _) if x.key() == y.key() => Some((3.0, format!("same Role `{}`", x.key()))),
        (Some(x), None, _, Some(y)) | (None, Some(x), Some(y), _) if x.key() == y.key() => {
            Some((1.5, format!("Role `{}` / prose maps to it", x.key())))
        }
        (None, None, Some(x), Some(y)) if x.key() == y.key() => {
            Some((1.0, format!("prose maps both to `{}`", x.key())))
        }
        _ => None,
    }
}

fn buckets<K: Ord + Clone>(
    keys: impl Iterator<Item = (usize, K)>,
    cap: usize,
    out: &mut HashSet<(usize, usize)>,
) {
    let mut b: BTreeMap<K, Vec<usize>> = BTreeMap::new();
    for (i, k) in keys {
        b.entry(k).or_default().push(i);
    }
    for v in b.values() {
        if v.len() < 2 || v.len() > cap {
            continue;
        }
        for (x, a) in v.iter().enumerate() {
            for c in v.iter().skip(x + 1) {
                if a != c {
                    out.insert(((*a).min(*c), (*a).max(*c)));
                }
            }
        }
    }
}

pub fn pairs(map: &Map, rep: &Report, cap: usize) -> Vec<Pair> {
    let vocab = &map.vocab;
    let fns: Vec<Item> = product_fns(map)
        .into_iter()
        .filter(|(_, f)| !f.trait_item && (f.tokens.len() >= 20 || f.stmts >= 3))
        .map(|(i, f)| {
            let explicit = f.role.as_deref().and_then(|r| vocab.parse_role(r).ok());
            let words = name_words(&f.name);
            let prose = format!("{} {}", f.doc, ident_words(&f.name).join(" "));
            Item {
                module: i,
                name: f.qual.clone(),
                line: f.line,
                derived: vocab.prose_role(&prose),
                explicit,
                sig: (f.params > 0).then(|| f.sig.clone()),
                words,
                doc: text_words(&f.doc),
                literals: f.literals.clone(),
                idents: f.idents.clone(),
            }
        })
        .collect();
    let mut out = fn_pairs(map, rep, &fns);
    out.extend(module_pairs(map));
    out.sort_by(|x, y| {
        y.same_role
            .cmp(&x.same_role)
            .then(y.score.total_cmp(&x.score))
            .then(x.a.cmp(&y.a))
            .then(x.b.cmp(&y.b))
    });
    out.truncate(cap);
    out
}

fn fn_pairs(map: &Map, rep: &Report, fns: &[Item]) -> Vec<Pair> {
    let n = fns.len().max(1) as f64;
    let mut cand: HashSet<(usize, usize)> = HashSet::new();
    buckets(
        fns.iter()
            .enumerate()
            .filter_map(|(i, f)| f.explicit.as_ref().map(|r| (i, r.key()))),
        usize::MAX,
        &mut cand,
    );
    // An explicit Role meets the items whose prose maps to the same role.
    let mut by_role: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, f) in fns.iter().enumerate() {
        if let Some(r) = f.explicit.as_ref().or(f.derived.as_ref()) {
            by_role.entry(r.key()).or_default().push(i);
        }
    }
    for v in by_role.values() {
        let explicit: Vec<usize> = v
            .iter()
            .copied()
            .filter(|i| fns.get(*i).is_some_and(|f| f.explicit.is_some()))
            .collect();
        if v.len() <= 6 || !explicit.is_empty() {
            for (x, a) in v.iter().enumerate() {
                for c in v.iter().skip(x + 1) {
                    let one_explicit = explicit.contains(a) || explicit.contains(c);
                    if v.len() <= 6 || one_explicit {
                        cand.insert(((*a).min(*c), (*a).max(*c)));
                    }
                }
            }
        }
    }
    buckets(
        fns.iter()
            .enumerate()
            .filter_map(|(i, f)| f.sig.clone().map(|s| (i, s))),
        8,
        &mut cand,
    );
    buckets(
        fns.iter()
            .enumerate()
            .flat_map(|(i, f)| f.words.iter().map(move |w| (i, w.clone()))),
        40,
        &mut cand,
    );
    buckets(
        fns.iter()
            .enumerate()
            .flat_map(|(i, f)| f.literals.iter().map(move |w| (i, w.clone()))),
        6,
        &mut cand,
    );
    buckets(
        fns.iter().enumerate().flat_map(|(i, f)| {
            f.doc
                .iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(move |w| (i, w.clone()))
        }),
        30,
        &mut cand,
    );

    let mut sig_df: HashMap<&str, usize> = HashMap::new();
    let mut word_df: HashMap<&str, usize> = HashMap::new();
    let mut lit_df: HashMap<&str, usize> = HashMap::new();
    for f in fns {
        if let Some(s) = &f.sig {
            *sig_df.entry(s.as_str()).or_insert(0) += 1;
        }
        for w in &f.words {
            *word_df.entry(w.as_str()).or_insert(0) += 1;
        }
        for l in &f.literals {
            *lit_df.entry(l.as_str()).or_insert(0) += 1;
        }
    }
    let docs = tfidf(&fns.iter().map(|f| f.doc.clone()).collect::<Vec<_>>());
    let mod_texts: Vec<Vec<String>> = map
        .mods
        .iter()
        .map(|m| text_words(m.doc.as_deref().unwrap_or("")))
        .collect();
    let mod_vecs = tfidf(&mod_texts);
    let idf = |w: &str| (n / word_df.get(w).copied().unwrap_or(1) as f64).ln() + 1.0;

    let mut cand: Vec<(usize, usize)> = cand.into_iter().collect();
    cand.sort_unstable();
    let mut out = Vec::new();
    for (ai, bi) in cand {
        let (Some(a), Some(b)) = (fns.get(ai), fns.get(bi)) else {
            continue;
        };
        if a.module == b.module || rep.clustered.contains(&((a.module, a.line), (b.module, b.line))) {
            continue;
        }
        let short_a = a.name.rsplit("::").next().unwrap_or(&a.name);
        let short_b = b.name.rsplit("::").next().unwrap_or(&b.name);
        if a.idents.iter().any(|x| x == short_b) || b.idents.iter().any(|x| x == short_a) {
            continue;
        }
        let mut score = 0.0;
        let mut signals = 0;
        let mut evidence = Vec::new();
        let mut same_role = false;
        if let Some((s, e)) = role_signal(a, b) {
            same_role = s >= 3.0;
            score += s;
            signals += 1;
            evidence.push(e);
        }
        if let (Some(x), Some(y)) = (&a.sig, &b.sig)
            && x == y
        {
            let df = sig_df.get(x.as_str()).copied().unwrap_or(99);
            if df <= 8 {
                score += 1.0 - (df.saturating_sub(2) as f64) * 0.08;
                signals += 1;
                evidence.push(format!("signature `{x}` ({df} fns have it)"));
            }
        }
        let inter: f64 = a.words.intersection(&b.words).map(|w| idf(w)).sum();
        let union: f64 = a.words.union(&b.words).map(|w| idf(w)).sum();
        let name_sim = if union > 0.0 { inter / union } else { 0.0 };
        if name_sim >= 0.5 {
            score += name_sim;
            signals += 1;
            let shared: Vec<&String> = a.words.intersection(&b.words).collect();
            evidence.push(format!(
                "names share {} ({:.2})",
                shared
                    .iter()
                    .map(|w| format!("`{w}`"))
                    .collect::<Vec<_>>()
                    .join(", "),
                name_sim
            ));
        }
        if let (Some(x), Some(y)) = (docs.get(ai), docs.get(bi)) {
            let c = cosine(x, y);
            if c >= 0.3 {
                score += 0.8 * c;
                signals += 1;
                evidence.push(format!("`///` lines alike ({c:.2})"));
            }
        }
        if let (Some(x), Some(y)) = (mod_vecs.get(a.module), mod_vecs.get(b.module)) {
            let c = cosine(x, y);
            if c >= 0.3 {
                score += 0.3 * c;
                evidence.push(format!("module roles alike ({c:.2})"));
            }
        }
        let shared_lits: Vec<&String> = a
            .literals
            .iter()
            .filter(|l| b.literals.contains(l) && lit_df.get(l.as_str()).copied().unwrap_or(99) <= 6)
            .collect();
        if !shared_lits.is_empty() {
            score += (0.5 * shared_lits.len() as f64).min(1.0);
            signals += 1;
            evidence.push(format!(
                "shared literals {}",
                shared_lits
                    .iter()
                    .take(3)
                    .map(|l| format!("`{}`", short(l, 40)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if signals >= 2 || same_role {
            out.push(Pair {
                kind: Kind::Function,
                a: (a.module, a.name.clone(), a.line),
                b: (b.module, b.name.clone(), b.line),
                score,
                same_role,
                evidence,
            });
        }
    }
    out
}

fn module_pairs(map: &Map) -> Vec<Pair> {
    let vocab = &map.vocab;
    let items: Vec<(usize, Option<Role>, Option<Role>)> = map
        .mods
        .iter()
        .enumerate()
        .filter(|(i, _)| map.product_module(*i))
        .map(|(i, m)| {
            (
                i,
                m.role.as_deref().and_then(|r| vocab.parse_role(r).ok()),
                m.doc.as_deref().and_then(|d| vocab.prose_role(d)),
            )
        })
        .collect();
    let mut by_key: BTreeMap<String, Vec<(usize, bool)>> = BTreeMap::new();
    for (i, explicit, derived) in &items {
        if let Some(r) = explicit {
            by_key.entry(r.key()).or_default().push((*i, true));
        } else if let Some(r) = derived {
            by_key.entry(r.key()).or_default().push((*i, false));
        }
    }
    let texts: Vec<Vec<String>> = map
        .mods
        .iter()
        .map(|m| text_words(m.doc.as_deref().unwrap_or("")))
        .collect();
    let vecs = tfidf(&texts);
    let mut out = Vec::new();
    for (key, v) in by_key {
        let explicit = v.iter().filter(|x| x.1).count();
        for (x, (a, ea)) in v.iter().enumerate() {
            for (b, eb) in v.iter().skip(x + 1) {
                let c = match (vecs.get(*a), vecs.get(*b)) {
                    (Some(p), Some(q)) => cosine(p, q),
                    _ => 0.0,
                };
                let (base, what) = match (ea, eb) {
                    (true, true) => (3.0, format!("same Role `{key}`")),
                    (true, false) | (false, true) => (1.5, format!("Role `{key}` / prose maps to it")),
                    (false, false) => (1.0, format!("prose maps both to `{key}`")),
                };
                // Prose-only matches need small groups and alike wording.
                if !(ea | eb) && (v.len() > 4 || c < 0.3) {
                    continue;
                }
                if (ea ^ eb) && explicit == 0 {
                    continue;
                }
                let mut evidence = vec![what];
                if c > 0.0 {
                    evidence.push(format!("`//!` lines alike ({c:.2})"));
                }
                out.push(Pair {
                    kind: Kind::Module,
                    a: (*a, String::new(), 1),
                    b: (*b, String::new(), 1),
                    score: base + 0.5 * c,
                    same_role: *ea && *eb,
                    evidence,
                });
            }
        }
    }
    out
}

fn side(map: &Map, s: &(usize, String, usize)) -> String {
    let rel = map.mods.get(s.0).map(|m| m.rel.as_str()).unwrap_or("");
    if s.1.is_empty() {
        format!("module `{rel}`")
    } else {
        format!("`{}` `{rel}:{}`", s.1, s.2)
    }
}

pub fn render_md(map: &Map, pairs: &[Pair]) -> String {
    let mut md = String::new();
    let _ = writeln!(
        md,
        "\n## Same purpose, different code\n\nPairs that may do one job with differently written code: hints to check by reading, not proof. \
         Signals: the same canonical Role (`xtask/vocabulary.toml`; pairs whose both sides carry it come first), the same rare \
         signature, similar names, similar `///` and `//!` lines (TF-IDF cosine), shared rare literals. {} pairs (cap 50):\n",
        pairs.len()
    );
    let _ = writeln!(
        md,
        "| # | Score | Kind | A | B | Evidence |\n|---:|---:|---|---|---|---|"
    );
    for (n, p) in pairs.iter().enumerate() {
        let _ = writeln!(
            md,
            "| {} | {:.2} | {} | {} | {} | {} |",
            n + 1,
            p.score,
            match p.kind {
                Kind::Function => "fn",
                Kind::Module => "module",
            },
            side(map, &p.a),
            side(map, &p.b),
            md_cell(&p.evidence.join("; "))
        );
    }
    md
}

pub fn render_json(map: &Map, pairs: &[Pair]) -> Value {
    let side_json = |s: &(usize, String, usize)| json!({"module": map.mods.get(s.0).map(|m| m.rel.clone()), "fn": s.1, "line": s.2});
    Value::Array(
        pairs
            .iter()
            .map(|p| {
                json!({"score": p.score, "same_role": p.same_role,
                       "kind": match p.kind { Kind::Function => "fn", Kind::Module => "module" },
                       "a": side_json(&p.a), "b": side_json(&p.b), "evidence": p.evidence})
            })
            .collect(),
    )
}
