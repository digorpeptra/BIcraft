//! The table of terms of each language (`docs/terms/<tag>.json`, docs/dev/translating.md, "Terms"): the
//! one word the interface uses for a measure, a slicer, a bookmark, and the check that every phrase
//! uses it. A phrase whose English holds a term must hold one of the ways its translation writes it
//! (`said`: the beginnings its inflected forms share), unless the table sets the phrase apart
//! because the word means something else there.
//!
//! Role: validate language

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

/// Where the tables are; `template.json` holds the terms and the phrases apart in every language.
pub const DIR: &str = "docs/terms";

/// A term of a language's table.
#[derive(Debug)]
struct Term {
    /// The English forms, in lower case.
    en: Vec<String>,
    /// What a translation holds one of, in lower case.
    said: Vec<String>,
    /// The phrases where the English word is not this term: the English, with ` [context]` when the
    /// phrase has one.
    apart: BTreeSet<String>,
}

/// The table of one language.
pub struct Terms {
    terms: Vec<Term>,
    /// Names in which a term is no term (`Power Query`), in lower case.
    names: Vec<String>,
}

fn strings(v: &Value, key: &str) -> Vec<String> {
    let list = v.get(key).and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn list(v: &Value) -> &[Value] {
    v.get("terms")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The English plural of a term.
fn plural(en: &str) -> String {
    match en.strip_suffix('y') {
        Some(stem) if !stem.ends_with(['a', 'e', 'o']) => format!("{stem}ies"),
        _ if en.ends_with(['s', 'x']) => format!("{en}es"),
        _ => format!("{en}s"),
    }
}

impl Terms {
    /// Reads the tables of a language and what is wrong in them.
    fn parse(template: &Value, own: &Value, tag: &str) -> (Terms, Vec<String>) {
        let mut errors = Vec::new();
        if own.get("language").and_then(Value::as_str) != Some(tag) {
            errors.push("`language` is not the file's name".to_string());
        }
        // a word may be two terms (a table of the model, the table visual): in the same order
        let mut left: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
        for t in list(own).iter().rev() {
            left.entry(super::text(t, "en")).or_default().push(t);
        }
        let mut terms = Vec::new();
        for t in list(template) {
            let en = super::text(t, "en");
            let Some(mine) = left.get_mut(en).and_then(Vec::pop) else {
                errors.push(format!("the term “{en}” is missing"));
                continue;
            };
            let to = super::text(mine, "to");
            if to.is_empty() {
                continue;
            }
            let mut said = strings(mine, "said");
            if said.is_empty() {
                said.push(to.to_string());
            }
            // "role (row-level security)" is the word before the parenthesis
            let word = en.split(" (").next().unwrap_or(en).to_lowercase();
            let mut forms = vec![plural(&word), word];
            forms.extend(strings(t, "also"));
            terms.push(Term {
                en: forms,
                said: said.iter().map(|s| s.to_lowercase()).collect(),
                apart: strings(t, "apart")
                    .into_iter()
                    .chain(strings(mine, "apart"))
                    .collect(),
            });
        }
        for (en, _) in left.iter().filter(|(_, v)| !v.is_empty()) {
            errors.push(format!("“{en}” is no term of {DIR}/template.json"));
        }
        // the longest first: a "visual calculation" is no "visual"
        terms.sort_by_key(|t| std::cmp::Reverse(t.en.iter().map(String::len).max()));
        let names = strings(template, "names")
            .iter()
            .map(|n| n.to_lowercase())
            .collect();
        (Terms { terms, names }, errors)
    }

    /// The tables of language `tag` under `root`, `None` when it has none.
    pub fn read(root: &Path, tag: &str) -> Result<Option<(Terms, Vec<String>)>, String> {
        let file = |stem: &str| -> Result<Option<Value>, String> {
            let path = root.join(DIR).join(format!("{stem}.json"));
            if !path.exists() {
                return Ok(None);
            }
            let src = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            serde_json::from_str(&src)
                .map(Some)
                .map_err(|e| format!("{DIR}/{stem}.json: {e}"))
        };
        let template = file(super::TEMPLATE)?.ok_or_else(|| format!("no {DIR}/template.json"))?;
        Ok(file(tag)?.map(|own| Terms::parse(&template, &own, tag)))
    }

    /// The phrases that say a term another way: the English, the term, the translation. `phrases`
    /// gives each English text, its context and its translation's forms.
    pub fn problems<'p>(
        &self,
        phrases: impl Iterator<Item = (&'p str, &'p str, Vec<&'p str>)>,
    ) -> Vec<String> {
        let mut out = Vec::new();
        let mut unused: BTreeSet<&str> = self
            .terms
            .iter()
            .flat_map(|t| &t.apart)
            .map(String::as_str)
            .collect();
        for (en, context, to) in phrases {
            let name = if context.is_empty() {
                en.to_string()
            } else {
                format!("{en} [{context}]")
            };
            unused.remove(name.as_str());
            let mut rest = words(en, &self.names);
            let to: Vec<String> = to
                .iter()
                .filter(|t| !t.is_empty())
                .map(|t| t.to_lowercase())
                .collect();
            for t in &self.terms {
                let mut found = false;
                for form in &t.en {
                    let padded = format!(" {form} ");
                    if rest.contains(&padded) {
                        rest = rest.replace(&padded, " | ");
                        found = true;
                    }
                }
                if found
                    && !t.apart.contains(&name)
                    && let Some(bad) = to.iter().find(|x| !t.said.iter().any(|s| x.contains(s)))
                {
                    out.push(format!(
                        "“{name}”: “{}” is not said “{}” in “{bad}”",
                        t.en.get(1).map_or("", String::as_str),
                        t.said.join("”, “")
                    ));
                }
            }
        }
        for en in unused {
            out.push(format!("“{en}” is set apart but no longer in the code"));
        }
        out
    }
}

/// The words of an English phrase, in lower case, one space around each: without its parameters,
/// what is code (`table.set_partition`, `<folder>`, `MEASURE`) and the `names`.
fn words(en: &str, names: &[String]) -> String {
    let mut text = String::new();
    let mut depth = 0u32;
    for c in en.chars() {
        match c {
            '{' | '<' => depth = depth.saturating_add(1),
            '}' | '>' if depth > 0 => {
                depth = depth.saturating_sub(1);
                text.push('|');
            }
            _ if depth == 0 => text.push(c),
            _ => {}
        }
    }
    let mut out = String::from(" ");
    for token in text.split_whitespace() {
        let bare = token.trim_matches(|c: char| !c.is_alphanumeric());
        let code = bare.contains(['.', '_', '=', '[', '\\', '@']) || bare.contains("//");
        let capitals = bare.len() > 1 && !bare.chars().any(char::is_lowercase);
        if code || capitals {
            out.push_str("| ");
            continue;
        }
        for word in token.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '\'')) {
            if !word.is_empty() {
                let w = word.to_lowercase();
                out.push_str(w.strip_suffix("'s").unwrap_or(w.trim_end_matches('\'')));
                out.push(' ');
            }
        }
        // a term does not go on over a comma or a full stop
        if token.ends_with([',', '.', ':', ';', ')', '…']) || token.contains('/') {
            out.push_str("| ");
        }
    }
    for n in names {
        out = out.replace(&format!(" {n} "), " | ");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn table(said: Value) -> Terms {
        let template = json!({
            "names": ["Power Query"],
            "terms": [
                {"en": "visual"},
                {"en": "visual calculation"},
                {"en": "query", "apart": ["Query the reader"]},
            ],
        });
        let own = json!({"language": "de", "terms": [
            {"en": "visual", "to": "Visual"},
            {"en": "visual calculation", "to": "visuelle Berechnung", "said": said},
            {"en": "query", "to": "Abfrage"},
        ]});
        let (t, errors) = Terms::parse(&template, &own, "de");
        assert!(errors.is_empty(), "{errors:?}");
        t
    }

    fn wrong(phrases: &[(&str, &str)]) -> Vec<String> {
        let apart = ("Query the reader", "Frage an den Leser");
        table(json!(["visuelle berechnung", "visuellen berechnung"])).problems(
            phrases
                .iter()
                .chain([&apart])
                .map(|(en, to)| (*en, "", vec![*to])),
        )
    }

    #[test]
    fn a_term_said_another_way_is_found() {
        assert!(wrong(&[("Delete query", "Abfrage löschen")]).is_empty());
        assert!(wrong(&[("Several queries", "Mehrere Abfragen")]).is_empty());
        let bad = wrong(&[("Delete query", "Anfrage löschen")]);
        assert_eq!(bad.len(), 1, "{bad:?}");
        assert!(
            bad[0].contains("Delete query") && bad[0].contains("abfrage"),
            "{bad:?}"
        );
        assert_eq!(wrong(&[("The query's name", "Der Name")]).len(), 1);
    }

    #[test]
    fn a_longer_term_is_not_its_words() {
        assert!(wrong(&[("Edit visual calculation", "Visuelle Berechnung bearbeiten")]).is_empty());
        assert_eq!(
            wrong(&[("Edit visual calculation", "Visual bearbeiten")]).len(),
            1
        );
    }

    #[test]
    fn names_parameters_and_code_are_no_terms() {
        for en in [
            "Power Query",
            "Open {query}",
            "Edit (query.set_name)",
            "The word QUERY",
            "/<query>/x",
        ] {
            assert!(wrong(&[(en, "…")]).is_empty(), "{en}");
        }
    }

    #[test]
    fn a_table_without_a_term_or_with_a_phrase_gone_says_so() {
        let template = json!({"terms": [{"en": "visual"}]});
        let own = json!({"language": "de", "terms": [{"en": "visuel", "to": "x"}]});
        let (_, errors) = Terms::parse(&template, &own, "de");
        assert_eq!(errors.len(), 2, "{errors:?}");
        let none = table(json!([])).problems(std::iter::empty());
        assert_eq!(none.len(), 1, "{none:?}");
    }
}
