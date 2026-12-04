//! The controlled vocabulary of `Role:` lines (`xtask/vocabulary.toml`): canonical verbs, nouns
//! and qualifiers with their synonyms, the parser of a Role line, and the mapping of free prose
//! through the same synonyms.
//! Role: parse role-line (vocabulary)

use std::collections::{BTreeMap, BTreeSet};

/// The vocabulary file, from the repository root.
pub const FILE: &str = "xtask/vocabulary.toml";

#[derive(Debug, Default, Clone)]
pub struct Vocab {
    /// word or synonym -> canonical verb
    pub verbs: BTreeMap<String, String>,
    pub nouns: BTreeMap<String, String>,
    pub qualifiers: BTreeMap<String, String>,
}

/// A Role line with its words made canonical.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Role {
    pub verb: String,
    /// Sorted, unique.
    pub nouns: Vec<String>,
    pub qualifiers: Vec<String>,
}

impl Role {
    /// `verb noun noun`: the key two items must share.
    pub fn key(&self) -> String {
        format!("{} {}", self.verb, self.nouns.join(" "))
    }
}

pub fn load(root: &std::path::Path) -> Result<Vocab, String> {
    let text = std::fs::read_to_string(root.join(FILE)).map_err(|e| format!("cannot read {FILE}: {e}"))?;
    parse(&text)
}

/// Reads the subset of TOML the file uses: `[verbs]`, `[nouns]` and `[qualifiers]` tables whose
/// entries are `word = ["synonym", ...]` on one line, and `#` comments.
pub fn parse(text: &str) -> Result<Vocab, String> {
    let mut v = Vocab::default();
    let mut section = String::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_string();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("{FILE}:{}: expected `word = [..]`", n + 1));
        };
        let key = key.trim().trim_matches('"').to_lowercase();
        let value = value.trim();
        let Some(list) = value.strip_prefix('[').and_then(|l| l.strip_suffix(']')) else {
            return Err(format!("{FILE}:{}: expected a one-line list", n + 1));
        };
        let map = match section.as_str() {
            "verbs" => &mut v.verbs,
            "nouns" => &mut v.nouns,
            "qualifiers" => &mut v.qualifiers,
            other => return Err(format!("{FILE}:{}: unknown table `[{other}]`", n + 1)),
        };
        if map.insert(key.clone(), key.clone()).is_some_and(|c| c != key) {
            return Err(format!("{FILE}:{}: `{key}` is already a synonym", n + 1));
        }
        for syn in list.split(',') {
            let syn = syn.trim().trim_matches('"').to_lowercase();
            if syn.is_empty() {
                continue;
            }
            if let Some(prev) = map.insert(syn.clone(), key.clone())
                && prev != key
            {
                return Err(format!(
                    "{FILE}:{}: `{syn}` maps to both `{prev}` and `{key}`",
                    n + 1
                ));
            }
        }
    }
    if v.verbs.is_empty() || v.nouns.is_empty() {
        return Err(format!("{FILE}: no [verbs] or no [nouns]"));
    }
    Ok(v)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let sub = prev.get(j).copied().unwrap_or(0) + usize::from(ca != *cb);
            let del = prev.get(j + 1).copied().unwrap_or(0) + 1;
            let ins = cur.get(j).copied().unwrap_or(0) + 1;
            cur.push(sub.min(del).min(ins));
        }
        prev = cur;
    }
    prev.last().copied().unwrap_or(0)
}

/// `word` with an English inflection removed, when the result is a known word.
fn lookup<'a>(map: &'a BTreeMap<String, String>, word: &str) -> Option<&'a String> {
    if let Some(c) = map.get(word) {
        return Some(c);
    }
    let candidates = [
        word.strip_suffix("ies").map(|s| format!("{s}y")),
        word.strip_suffix("es").map(str::to_string),
        word.strip_suffix('s').map(str::to_string),
        word.strip_suffix("ing").map(str::to_string),
        word.strip_suffix("ing").map(|s| format!("{s}e")),
        word.strip_suffix("ed").map(str::to_string),
        word.strip_suffix("ed").map(|s| format!("{s}e")),
        word.strip_suffix('d').map(str::to_string),
        word.strip_suffix("er").map(str::to_string),
        word.strip_suffix("er").map(|s| format!("{s}e")),
    ];
    candidates
        .into_iter()
        .flatten()
        .filter(|c| c.len() >= 3)
        .find_map(|c| map.get(&c))
}

impl Vocab {
    fn hint(&self, word: &str, map: &BTreeMap<String, String>, what: &str) -> String {
        let best = map
            .keys()
            .map(|k| (levenshtein(word, k), k))
            .filter(|(d, k)| *d <= 2.min(k.len() / 3 + 1))
            .min();
        let other = if what != "verb" && self.verbs.contains_key(word) {
            " (it is a verb; the verb comes first)"
        } else if what == "verb" && self.nouns.contains_key(word) {
            " (it is a noun; a Role line starts with a verb)"
        } else {
            ""
        };
        match best {
            Some((_, k)) => format!("unknown {what} `{word}`{other}: did you mean `{k}`?"),
            None => format!("unknown {what} `{word}`{other}: add it to {FILE}"),
        }
    }

    /// Parses `<verb> <noun> [<noun>…] [(<qualifier>[, <qualifier>…])]`.
    pub fn parse_role(&self, text: &str) -> Result<Role, Vec<String>> {
        let text = text.trim().trim_end_matches('.');
        let (main, quals) = match text.split_once('(') {
            Some((m, q)) => (m, q.trim_end().trim_end_matches(')')),
            None => (text, ""),
        };
        let mut errors = Vec::new();
        let words: Vec<String> = main.split_whitespace().map(str::to_lowercase).collect();
        let Some((verb, nouns)) = words.split_first() else {
            return Err(vec![
                "empty Role line: write `Role: <verb> <noun> [(<qualifier>)]`".into(),
            ]);
        };
        let verb = match self.verbs.get(verb.as_str()) {
            Some(c) => c.clone(),
            None => {
                errors.push(self.hint(verb, &self.verbs, "verb"));
                String::new()
            }
        };
        if nouns.is_empty() {
            errors.push("a Role line needs at least one noun after its verb".into());
        }
        let mut canon = BTreeSet::new();
        for n in nouns {
            match self.nouns.get(n.as_str()) {
                Some(c) => {
                    canon.insert(c.clone());
                }
                None => errors.push(self.hint(n, &self.nouns, "noun")),
            }
        }
        let mut qualifiers = BTreeSet::new();
        for q in quals.split(',').map(|q| q.trim().to_lowercase()) {
            if q.is_empty() {
                continue;
            }
            match self.qualifiers.get(&q) {
                Some(c) => {
                    qualifiers.insert(c.clone());
                }
                None => errors.push(self.hint(&q, &self.qualifiers, "qualifier")),
            }
        }
        if errors.is_empty() {
            Ok(Role {
                verb,
                nouns: canon.into_iter().collect(),
                qualifiers: qualifiers.into_iter().collect(),
            })
        } else {
            Err(errors)
        }
    }

    /// The first verb and the nouns that free prose (a doc line, a function name split into
    /// words) maps to through the synonyms: the fallback when there is no Role line.
    pub fn prose_role(&self, text: &str) -> Option<Role> {
        let words: Vec<String> = text
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .flat_map(|w| {
                let w = w.to_lowercase();
                let mut parts = vec![w.clone()];
                if w.contains('-') {
                    parts.extend(w.split('-').map(str::to_string));
                }
                parts
            })
            .filter(|w| w.len() >= 2)
            .collect();
        let verb = words.iter().find_map(|w| lookup(&self.verbs, w)).cloned()?;
        let nouns: BTreeSet<String> = words
            .iter()
            .filter_map(|w| lookup(&self.nouns, w))
            .cloned()
            .collect();
        if nouns.is_empty() {
            return None;
        }
        Some(Role {
            verb,
            nouns: nouns.into_iter().collect(),
            qualifiers: Vec::new(),
        })
    }
}

/// Splits an identifier into lower-case words (`parseColor`, `color_from_hex`).
pub fn ident_words(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in name.chars() {
        if c == '_' || c == '-' {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_uppercase() && prev_lower && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        cur.extend(c.to_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
