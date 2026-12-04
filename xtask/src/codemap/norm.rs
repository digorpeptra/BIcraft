//! Token normalisation and near-duplicate clustering of `cargo xtask map --dupes`.
//! Role: group function (dupes)
//!
//! A body becomes a sequence of token ids: identifiers become one placeholder (keywords stay),
//! literals become their kind (string, number, float, char, bytes), punctuation and delimiters
//! stay, and comments and layout are gone with the lexer. Two bodies are near-identical when the
//! Jaccard similarity of their sets of 8-token shingles reaches the threshold; candidate pairs
//! come from MinHash bands, then every pair is checked exactly.

use std::collections::{HashMap, HashSet};

use proc_macro2::{Delimiter, TokenStream, TokenTree};

/// Tokens per shingle.
const K: usize = 8;
/// MinHash functions, read as `BANDS` bands of `ROWS`.
const BANDS: usize = 8;
const ROWS: usize = 4;
/// A bucket larger than this compares each member with its first few only.
const BUCKET_ALL_PAIRS: usize = 40;
/// Bodies whose distinct shingles are below this share of their shingles are repetitive tables
/// (a `match` mapping variants to strings, a list of pushes): left out.
const MIN_DISTINCT_SHARE: f64 = 0.3;

const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false",
    "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
    "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while",
    "yield",
];

/// 64-bit FNV-1a: stable across runs and platforms.
pub fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

pub fn hash_ids(ids: &[u64]) -> u64 {
    let mut bytes = Vec::with_capacity(ids.len() * 8);
    for id in ids {
        bytes.extend_from_slice(&id.to_le_bytes());
    }
    fnv(&bytes)
}

/// The kind a literal normalises to.
pub fn literal_kind(s: &str) -> &'static str {
    if s.starts_with('"') || s.starts_with("r\"") || s.starts_with("r#") {
        "$str"
    } else if s.starts_with("b\"") || s.starts_with("br") || s.starts_with("c\"") {
        "$bytes"
    } else if s.starts_with('\'') || s.starts_with("b'") {
        "$char"
    } else if is_float(s) {
        "$float"
    } else {
        "$int"
    }
}

fn is_float(s: &str) -> bool {
    if s.starts_with("0x") || s.starts_with("0b") || s.starts_with("0o") {
        return false;
    }
    if s.ends_with("f32") || s.ends_with("f64") {
        return true;
    }
    for suffix in [
        "usize", "isize", "u128", "i128", "u64", "i64", "u32", "i32", "u16", "i16", "u8", "i8",
    ] {
        if s.ends_with(suffix) {
            return false;
        }
    }
    s.contains(['.', 'e', 'E'])
}

fn walk(ts: TokenStream, f: &mut dyn FnMut(&str)) {
    for tt in ts {
        match tt {
            TokenTree::Ident(i) => {
                let s = i.to_string();
                if KEYWORDS.contains(&s.as_str()) {
                    f(&s);
                } else {
                    f("$id");
                }
            }
            TokenTree::Literal(l) => f(literal_kind(&l.to_string())),
            TokenTree::Punct(p) => {
                let mut b = [0u8; 4];
                f(p.as_char().encode_utf8(&mut b));
            }
            TokenTree::Group(g) => {
                let (o, c) = match g.delimiter() {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::Brace => ("{", "}"),
                    Delimiter::None => ("", ""),
                };
                if !o.is_empty() {
                    f(o);
                }
                walk(g.stream(), f);
                if !c.is_empty() {
                    f(c);
                }
            }
        }
    }
}

/// Normalised token texts of a token stream.
#[cfg(test)]
pub fn normalised_text(ts: TokenStream) -> Vec<String> {
    let mut out = Vec::new();
    walk(ts, &mut |s| out.push(s.to_string()));
    out
}

/// Normalised token ids of a token stream.
pub fn normalise(ts: TokenStream) -> Vec<u64> {
    let mut out = Vec::new();
    walk(ts, &mut |s| out.push(fnv(s.as_bytes())));
    out
}

/// One function body to cluster.
pub struct Shape {
    pub tokens: Vec<u64>,
    pub stmts: usize,
}

/// Clustering thresholds.
pub struct Opts {
    pub min_tokens: usize,
    pub min_stmts: usize,
    /// Least Jaccard similarity of two bodies' shingle sets.
    pub threshold: f64,
}

/// A group of near-identical bodies.
#[derive(Debug, Clone)]
pub struct Cluster {
    /// Indexes into the shapes, ascending.
    pub members: Vec<usize>,
    /// Every member has the same normalised body.
    pub exact: bool,
    /// Least similarity of the pairs that joined it.
    pub min_sim: f64,
}

fn shingles(tokens: &[u64]) -> Vec<u64> {
    let mut v: Vec<u64> = tokens.windows(K).map(hash_ids).collect();
    v.sort_unstable();
    v.dedup();
    v
}

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Jaccard similarity of two sorted, deduplicated sets.
pub fn jaccard(a: &[u64], b: &[u64]) -> f64 {
    let (mut i, mut j, mut shared) = (0, 0, 0usize);
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        match x.cmp(y) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let union = a.len() + b.len() - shared;
    if union == 0 {
        0.0
    } else {
        shared as f64 / union as f64
    }
}

struct Dsu(Vec<usize>);

impl Dsu {
    fn find(&mut self, mut x: usize) -> usize {
        while let Some(&p) = self.0.get(x) {
            if p == x {
                break;
            }
            let gp = self.0.get(p).copied().unwrap_or(p);
            if let Some(slot) = self.0.get_mut(x) {
                *slot = gp;
            }
            x = p;
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb
            && let Some(slot) = self.0.get_mut(ra.max(rb))
        {
            *slot = ra.min(rb);
        }
    }
}

/// Whether a body is large enough and not a repetitive table.
pub fn eligible(shape: &Shape, opts: &Opts) -> bool {
    if shape.tokens.len() < opts.min_tokens && shape.stmts < opts.min_stmts {
        return false;
    }
    let total = shape.tokens.len().saturating_sub(K - 1);
    total > 0 && shingles(&shape.tokens).len() as f64 / total as f64 >= MIN_DISTINCT_SHARE
}

/// Clusters of near-identical bodies, ordered by their first member.
pub fn cluster(shapes: &[Shape], opts: &Opts) -> Vec<Cluster> {
    let sets: Vec<Option<Vec<u64>>> = shapes
        .iter()
        .map(|s| eligible(s, opts).then(|| shingles(&s.tokens)))
        .collect();
    let mut buckets: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, set) in sets.iter().enumerate() {
        let Some(set) = set else { continue };
        if set.is_empty() {
            continue;
        }
        let mins: Vec<u64> = (0..BANDS * ROWS)
            .map(|h| {
                let seed = splitmix(h as u64 + 1);
                set.iter().map(|s| splitmix(s ^ seed)).min().unwrap_or(0)
            })
            .collect();
        for (band, rows) in mins.chunks(ROWS).enumerate() {
            let mut key = rows.to_vec();
            key.push(band as u64);
            buckets.entry(hash_ids(&key)).or_default().push(i);
        }
    }
    let mut keys: Vec<&u64> = buckets.keys().collect();
    keys.sort_unstable();
    let mut dsu = Dsu((0..shapes.len()).collect());
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut sims: Vec<(usize, usize, f64)> = Vec::new();
    for key in keys {
        let Some(members) = buckets.get(key) else {
            continue;
        };
        let firsts = if members.len() > BUCKET_ALL_PAIRS {
            4
        } else {
            members.len()
        };
        for (ai, &a) in members.iter().enumerate().take(firsts) {
            for &b in members.iter().skip(ai + 1) {
                if !seen.insert((a, b)) {
                    continue;
                }
                let (Some(Some(sa)), Some(Some(sb))) = (sets.get(a), sets.get(b)) else {
                    continue;
                };
                let sim = jaccard(sa, sb);
                if sim >= opts.threshold {
                    dsu.union(a, b);
                    sims.push((a, b, sim));
                }
            }
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for (a, b, _) in &sims {
        for x in [*a, *b] {
            let r = dsu.find(x);
            groups.entry(r).or_default().push(x);
        }
    }
    let mut out: Vec<Cluster> = groups
        .into_iter()
        .map(|(root, mut members)| {
            members.sort_unstable();
            members.dedup();
            let full: Vec<u64> = members
                .iter()
                .filter_map(|m| shapes.get(*m).map(|s| hash_ids(&s.tokens)))
                .collect();
            let exact = full.windows(2).all(|w| w.first() == w.get(1));
            let min_sim = sims
                .iter()
                .filter(|(a, _, _)| dsu.find(*a) == root)
                .map(|(_, _, s)| *s)
                .fold(1.0, f64::min);
            Cluster {
                members,
                exact,
                min_sim,
            }
        })
        .collect();
    out.sort_by_key(|c| c.members.first().copied().unwrap_or(0));
    out
}
