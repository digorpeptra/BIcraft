//! Two names of a model that differ only by letter case in any script, or by how their accents are
//! written (`é` in one character or as `e` and an accent). The evaluator folds case, macOS takes both
//! forms for one file name, and a reader sees one name, so an edit that would make such a pair is
//! refused, with both names. So is a loaded table named as a shared query. Pairs a file already holds stay as they are, and names equal but for
//! ASCII case are refused where each command checks its name.
//! Role: validate model

use std::collections::{HashMap, HashSet};

use bicraft_collation::Collation;
use bicraft_model::{SemanticModel, Table};
use serde_json::Value;

/// Accents and marks written as characters of their own.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}'
        | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
}

/// Equal for two names that are twins, or the same. The count of characters keeps apart what the
/// collation alone takes for equal (`ß` and `ss`, a zero-width space and nothing).
fn key(name: &str) -> (usize, Vec<u8>) {
    let lower = name.to_lowercase();
    let mut bytes = Vec::new();
    Collation::default().sort_bytes(&lower, &mut bytes);
    (lower.chars().filter(|c| !is_mark(*c)).count(), bytes)
}

/// What an object is, and its name.
type Named<'a> = (&'static str, &'a str);
/// The names that must differ from each other.
type Scope<'a> = Vec<Named<'a>>;

fn listed<'a>(kind: &'static str, v: Option<&'a Value>) -> impl Iterator<Item = Named<'a>> {
    let items = v.and_then(Value::as_array).into_iter().flatten();
    items.filter_map(move |x| Some((kind, x.get("name")?.as_str()?)))
}

fn members(t: &Table) -> Scope<'_> {
    let columns = t.columns.iter().map(|c| ("column", c.name.as_str()));
    let measures = t.measures.iter().map(|x| ("measure", x.name.as_str()));
    columns.chain(measures).collect()
}

fn scopes(m: &SemanticModel) -> impl Iterator<Item = Scope<'_>> {
    let tables = m.tables.iter().map(|t| ("table", t.name.as_str()));
    let shared = m
        .expressions
        .iter()
        .map(|e| ("shared expression", e.name.as_str()));
    let measures = m.tables.iter().flat_map(|t| &t.measures);
    let whole: [Scope<'_>; 4] = [
        tables.chain(shared).collect(),
        measures.map(|x| ("measure", x.name.as_str())).collect(),
        m.roles.iter().map(|r| ("role", r.name.as_str())).collect(),
        listed("perspective", m.extra.get("perspectives")).collect(),
    ];
    fn hierarchies(t: &Table) -> Scope<'_> {
        listed("hierarchy", t.extra.get("hierarchies")).collect()
    }
    whole
        .into_iter()
        .chain(m.tables.iter().map(members))
        .chain(m.tables.iter().map(hierarchies))
}

/// The pairs of twins of `m`, each once.
fn twins(m: &SemanticModel) -> Vec<(Named<'_>, Named<'_>)> {
    let mut out = Vec::new();
    for scope in scopes(m) {
        // most models have only ASCII names, whose twins each command refuses itself
        if scope.iter().all(|(_, n)| n.is_ascii()) {
            continue;
        }
        let mut seen: HashMap<_, Named<'_>> = HashMap::with_capacity(scope.len());
        for (kind, name) in scope {
            match seen.get(&key(name)) {
                Some(first) if !first.1.eq_ignore_ascii_case(name) => out.push((*first, (kind, name))),
                Some(_) => {}
                None => {
                    seen.insert(key(name), (kind, name));
                }
            }
        }
    }
    out
}

/// The tables loaded by a query that share their name with a shared query: one name in Power Query.
fn shared_queries(m: &SemanticModel) -> impl Iterator<Item = &str> {
    let loaded = |t: &&Table| {
        t.partitions
            .iter()
            .any(|p| p.source_type.eq_ignore_ascii_case("m"))
    };
    let shared = |name: &str| m.expressions.iter().any(|e| e.name.eq_ignore_ascii_case(name));
    let tables = m.tables.iter().filter(loaded).map(|t| t.name.as_str());
    tables.filter(move |n| shared(n))
}

fn same_name(name: &str) -> String {
    format!(
        "a shared expression named `{name}` already exists; a table loaded by a query cannot share its name"
    )
}

fn cannot_tell(a: Named<'_>, b: Named<'_>) -> String {
    format!(
        "the {} `{}` and the {} `{}` would differ only by letter case or by how their accents are written, \
         so a formula could not tell them apart; pick another name",
        a.0, a.1, b.0, b.1
    )
}

/// Refuses `after` when it holds twins, or a table and a shared query of one name, `before` did not.
pub(crate) fn check(before: &SemanticModel, after: &SemanticModel) -> Result<(), String> {
    if let Some(name) = shared_queries(after).find(|n| !shared_queries(before).any(|b| b == *n)) {
        return Err(same_name(name));
    }
    let made = twins(after);
    if made.is_empty() {
        return Ok(());
    }
    let had: HashSet<_> = twins(before).into_iter().map(|(a, b)| (a.1, b.1)).collect();
    let new = made
        .into_iter()
        .find(|(a, b)| !had.contains(&(a.1, b.1)) && !had.contains(&(b.1, a.1)));
    match new {
        None => Ok(()),
        Some((a, b)) => Err(cannot_tell(a, b)),
    }
}

/// What [`check`] refuses, of a model put together from two others: each name, and why.
pub(crate) fn problems(m: &SemanticModel) -> Vec<(String, String)> {
    let shared = shared_queries(m).map(|n| (format!("table `{n}`"), same_name(n)));
    let twins = twins(m).into_iter();
    shared
        .chain(twins.map(|(a, b)| (format!("{} `{}`", b.0, b.1), cannot_tell(a, b))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::key;

    #[test]
    fn twins_differ_by_case_or_the_form_of_accents_alone() {
        for (a, b) in [
            ("\u{c9}t\u{e9}", "\u{e9}T\u{c9}"),
            ("\u{e9}t\u{e9}", "e\u{301}te\u{301}"),
            ("\u{416}", "\u{436}"),
            ("\u{1ebf}", "e\u{302}\u{301}"),
        ] {
            assert_eq!(key(a), key(b), "{a} {b}");
        }
        for (a, b) in [
            ("\u{e9}t\u{e9}", "ete"),
            ("stra\u{df}e", "strasse"),
            ("a\u{200b}", "a"),
            ("\u{131}", "i"),
            ("\u{130}", "i"),
            ("\u{1f600}", "\u{1f4c8}"),
            ("a\u{a0}b", "a b"),
        ] {
            assert_ne!(key(a), key(b), "{a} {b}");
        }
    }
}
