//! `cargo xtask lang`: the catalogue files behind the interface's languages
//! (`crates/ui/lang/<tag>.json`, docs/dev/translating.md).
//!
//! `cargo xtask lang` collects every phrase of the interface ([`extract`]) into `template.json`,
//! adds the missing ones to each language's file, writes `fr.json` from the French in the code,
//! and prints what each language has and lacks. A translation whose English is gone is set apart
//! in the file's `unused` list, where the translator can still copy it; `--prune` drops that list.
//! `cargo xtask lang --new TAG NAME` starts a file.
//!
//! `cargo xtask lang --check` (part of `cargo xtask ci`) writes nothing. It fails on a file that
//! does not read, a phrase no longer in the code, a lost or invented parameter, a plural form the
//! language does not have, a control character, and a template or French file that no longer
//! matches the code. A missing translation never fails it: it shows in English.
//!
//! Role: validate language

mod extract;
#[path = "../../../crates/ui/src/plural_rules.rs"]
mod plural_rules;
mod terms;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde_json::{Map, Value, json};

const DIR: &str = "crates/ui/lang";
const TEMPLATE: &str = "template";
/// Written from the code, never by a translator.
const FRENCH: &str = "fr";

/// The folders whose sources show the interface's phrases.
const SOURCES: &[&str] = &[
    "crates/ui/src",
    "apps/bicraft-desktop/src",
    "apps/bicraft-web/src",
];

/// What each DAX function does, shown beside its name as a formula is typed.
const FUNCTIONS: &str = "crates/dax/src/catalog/descriptions.rs";

/// A phrase of the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Phrase {
    en: String,
    /// The English singular of a phrase that counts things.
    en_one: Option<String>,
    fr: String,
    fr_one: Option<String>,
    /// When the same English has two translations: the French, or the words after its `##` when
    /// both have the same French.
    context: String,
    note: String,
    /// Its parameters are controls, drawn in the order of the English.
    controls: bool,
}

/// What tells two phrases of a file apart: English, context, whether it counts.
type Key = (String, String, bool);

impl Phrase {
    fn key(&self) -> Key {
        (self.en.clone(), self.context.clone(), self.en_one.is_some())
    }

    /// The entry of a file, `to` being its translation.
    fn entry(&self, to: Value) -> Value {
        let mut m = Map::new();
        m.insert("en".into(), json!(self.en));
        if let Some(one) = &self.en_one {
            m.insert("en_one".into(), json!(one));
        }
        if !self.context.is_empty() {
            m.insert("context".into(), json!(self.context));
        }
        if !self.note.is_empty() {
            m.insert("note".into(), json!(self.note));
        }
        m.insert("to".into(), to);
        Value::Object(m)
    }

    /// The empty translation in language `tag`.
    fn blank(&self, tag: &str) -> Value {
        if self.en_one.is_none() {
            return json!("");
        }
        plural_rules::forms(primary(tag))
            .iter()
            .map(|f| ((*f).to_string(), json!("")))
            .collect::<Map<_, _>>()
            .into()
    }
}

fn primary(tag: &str) -> &str {
    tag.split('-').next().unwrap_or(tag)
}

/// The plural forms of `tag`, each with the first numbers that take it, for the translator.
fn forms_said(tag: &str) -> String {
    let lang = primary(tag);
    let said: Vec<String> = plural_rules::forms(lang)
        .iter()
        .map(|f| {
            let n: Vec<String> = (0..=100)
                .chain([1_000_000])
                .filter(|n| plural_rules::form(lang, *n) == *f)
                .take(3)
                .map(|n| n.to_string())
                .collect();
            format!("{f} ({}…)", n.join(", "))
        })
        .collect();
    said.join(", ")
}

/// The parameters of a text: `{name}`, and the `{}` of a few engine reasons.
fn params(text: &str) -> BTreeSet<String> {
    params_in_order(text).into_iter().collect()
}

fn params_in_order(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some((_, after)) = rest.split_once('{') {
        let Some((name, tail)) = after.split_once('}') else {
            break;
        };
        if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            out.push(name.to_string());
        }
        rest = tail;
    }
    out
}

/// The phrases of the source files `(path, text)`, in English order, and what is wrong in them.
fn collect(files: &[(String, String)]) -> Result<(Vec<Phrase>, Vec<String>), String> {
    let mut fns = HashMap::new();
    for (name, src) in files {
        extract::pair_fns(src.parse().map_err(|e| format!("{name}: {e}"))?, &mut fns);
    }
    let mut errors = Vec::new();
    // by English and whether it counts: by context, the first find, the places and kinds
    type Uses = BTreeMap<String, (extract::Found, BTreeSet<String>, BTreeSet<String>)>;
    let mut by: BTreeMap<(String, bool), Uses> = BTreeMap::new();
    let buttons = files
        .iter()
        .find(|(n, _)| n.ends_with("registry_table.rs"))
        .map(|(_, s)| extract::buttons(s))
        .transpose()?
        .unwrap_or_default();
    for (name, src) in files {
        let e = extract::scan(name, src, &fns, &buttons)?;
        errors.extend(e.errors);
        for (file, line, text) in e.stray {
            errors.push(format!(
                "{file}:{line}: “{text}” reads as French and is in no phrase: hand it to `l.t`, `tr!` or `trn!` with its English"
            ));
        }
        for mut f in e.found {
            let at = format!("{}:{}", f.file, f.line);
            let context = match f.fr.split_once("##") {
                Some((fr, words)) => {
                    let (fr, words) = (fr.to_string(), words.to_string());
                    if f.one.is_some() {
                        errors.push(format!("{at}: a counted phrase takes no `##`"));
                    }
                    f.fr = fr;
                    words
                }
                None => f.fr.clone(),
            };
            let (en, fr) = (params(&f.en), params(&f.fr));
            let one = f.one.as_ref().map(|(a, b)| (params(a), params(b)));
            if en != fr {
                errors.push(format!(
                    "{at}: “{}” and its French have different parameters",
                    f.en
                ));
            }
            let given = f.args.as_ref().is_some_and(|a| {
                let all: BTreeSet<String> = one.iter().flat_map(|(a, _)| a).chain(&en).cloned().collect();
                let mut a = a.clone();
                // a counted phrase may leave its number out
                if one.is_some() && !all.contains("n") {
                    a.remove("n");
                }
                a != all
            });
            if given {
                errors.push(format!(
                    "{at}: the values given to “{}” are not its parameters",
                    f.en
                ));
            }
            let module = Path::new(&f.file)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let u = by
                .entry((f.en.clone(), f.one.is_some()))
                .or_default()
                .entry(context.clone())
                .or_insert_with(|| (f.clone(), BTreeSet::new(), BTreeSet::new()));
            if u.0.fr != f.fr {
                errors.push(format!(
                    "{at}: “{}” has two French texts for the meaning “{context}”: “{}” and “{}”",
                    f.en, u.0.fr, f.fr
                ));
            }
            u.1.insert(module);
            u.2.extend(f.kind.map(str::to_string));
        }
    }
    let mut out = Vec::new();
    for ((en, _), uses) in by {
        let many = uses.len() > 1;
        for (context, (f, modules, kinds)) in uses {
            if !many && context != f.fr {
                errors.push(format!(
                    "{}:{}: “{en}” has one meaning: leave out `##{context}`",
                    f.file, f.line
                ));
            }
            let mut note: Vec<String> = kinds.into_iter().collect();
            let mut at: Vec<String> = modules.into_iter().collect();
            if at.len() > 3 {
                at.truncate(3);
                at.push("…".into());
            }
            note.push(format!("in {}", at.join(", ")));
            if en.trim() != en {
                note.push("keep the space at its end or start: it joins another text".into());
            }
            let p = params(&en);
            if !p.is_empty() {
                let names: Vec<String> = p.iter().map(|x| format!("{{{x}}}")).collect();
                note.push(format!("keep {}", names.join(" ")));
                if f.controls {
                    note.push("each is a box or a list on the screen: keep their order".into());
                }
            }
            out.push(Phrase {
                en: en.clone(),
                en_one: f.one.as_ref().map(|o| o.0.clone()),
                fr_one: f.one.as_ref().map(|o| o.1.clone()),
                context: if many { context } else { String::new() },
                fr: f.fr,
                note: note.join("; "),
                controls: f.controls,
            });
        }
    }
    Ok((out, errors))
}

fn sources(root: &Path) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for dir in SOURCES {
        let list = std::fs::read_dir(root.join(dir)).map_err(|e| format!("{dir}: {e}"))?;
        for e in list {
            let p = e.map_err(|e| format!("{dir}: {e}"))?.path();
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            // the tests' words, the extraction's own examples and the plural rules are no phrases
            if name.ends_with(".rs") && !name.ends_with("tests.rs") && name != "i18n.rs" {
                let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                out.push((format!("{dir}/{name}"), text));
            }
        }
    }
    let text = std::fs::read_to_string(root.join(FUNCTIONS)).map_err(|e| format!("{FUNCTIONS}: {e}"))?;
    out.push((FUNCTIONS.to_string(), text));
    out.sort();
    Ok(out)
}

/// A language's file.
#[derive(Debug, Clone, PartialEq)]
struct Catalogue {
    /// Every key but the lists, in the order written.
    head: Map<String, Value>,
    phrases: Vec<Value>,
    unused: Vec<Value>,
}

fn text<'v>(v: &'v Value, key: &str) -> &'v str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn key_of(e: &Value) -> Key {
    (
        text(e, "en").to_string(),
        text(e, "context").to_string(),
        e.get("en_one").is_some(),
    )
}

/// The texts of a translation, with their plural forms.
fn texts(to: &Value) -> Vec<(&str, &str)> {
    match to {
        Value::String(s) => vec![("", s)],
        Value::Object(m) => m
            .iter()
            .filter_map(|(k, v)| Some((k.as_str(), v.as_str()?)))
            .collect(),
        _ => Vec::new(),
    }
}

fn translated(e: &Value) -> bool {
    e.get("to").is_some_and(|to| {
        let t = texts(to);
        !t.is_empty() && t.iter().all(|(_, s)| !s.is_empty())
    })
}

impl Catalogue {
    fn new(tag: &str, name: &str) -> Catalogue {
        let head = json!({
            "language": tag,
            "name": name,
            "state": "automatic",
            "reviewed_by": "",
            "reviewed_on": "",
        });
        Catalogue {
            head: head.as_object().cloned().unwrap_or_default(),
            phrases: Vec::new(),
            unused: Vec::new(),
        }
    }

    fn parse(src: &str) -> Result<Catalogue, String> {
        let v: Value = serde_json::from_str(src).map_err(|e| e.to_string())?;
        let Value::Object(mut head) = v else {
            return Err("not a JSON object".into());
        };
        let mut list = |k: &str| match head.remove(k) {
            Some(Value::Array(a)) => Ok(a),
            None if k == "unused" => Ok(Vec::new()),
            _ => Err(format!("no `{k}` list")),
        };
        Ok(Catalogue {
            phrases: list("phrases")?,
            unused: list("unused")?,
            head,
        })
    }

    /// One phrase per line, so that a change shows as one line on GitHub.
    fn write(&self) -> String {
        let mut out = String::from("{\n");
        for (k, v) in &self.head {
            out.push_str(&format!("  {}: {v},\n", json!(k)));
        }
        let mut list = |name: &str, items: &[Value], last: bool| {
            out.push_str(&format!("  \"{name}\": ["));
            for (i, e) in items.iter().enumerate() {
                let sep = if i == 0 { "\n" } else { ",\n" };
                out.push_str(&format!("{sep}    {}", line(e)));
            }
            out.push_str(if last { "\n  ]\n" } else { "\n  ],\n" });
        };
        list("phrases", &self.phrases, self.unused.is_empty());
        if !self.unused.is_empty() {
            list("unused", &self.unused, true);
        }
        out.push_str("}\n");
        out
    }

    fn tag(&self) -> &str {
        self.head
            .get("language")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    /// Brings the phrases in line with the code's: keeps the translations, adds the missing
    /// entries, sets apart the translations without a phrase. Gives the number added and set apart.
    fn merge(&mut self, code: &[Phrase]) -> (usize, usize) {
        let mut old: BTreeMap<Key, Value> = BTreeMap::new();
        for e in self.unused.drain(..).chain(self.phrases.drain(..)) {
            if translated(&e) || !old.contains_key(&key_of(&e)) {
                old.insert(key_of(&e), e);
            }
        }
        let tag = self.tag().to_string();
        let (mut added, mut used) = (0, BTreeSet::new());
        for p in code {
            let key = p.key();
            // the same English under another context: its French was reworded, or it got or lost
            // a second meaning, and the translation still helps
            let found = old.get_key_value(&key).or_else(|| {
                let mut same = old
                    .iter()
                    .filter(|(k, e)| k.0 == key.0 && k.2 == key.2 && translated(e));
                same.next().filter(|_| same.next().is_none())
            });
            let mut to = p.blank(&tag);
            if let Some((k, e)) = found {
                used.insert(k.clone());
                match (&mut to, e.get("to")) {
                    (Value::Object(forms), Some(Value::Object(have))) => {
                        for (f, t) in forms.iter_mut() {
                            if let Some(h) = have.get(f) {
                                *t = h.clone();
                            }
                        }
                    }
                    (Value::String(t), Some(Value::String(h))) => t.clone_from(h),
                    _ => {}
                }
            } else {
                added += 1;
            }
            self.phrases.push(p.entry(to));
        }
        self.unused = old
            .into_iter()
            .filter(|(k, e)| !used.contains(k) && translated(e))
            .map(|(_, e)| e)
            .collect();
        (added, self.unused.len())
    }

    /// What is wrong in the file.
    fn problems(&self, stem: &str, code: &[Phrase]) -> Vec<String> {
        let mut out = Vec::new();
        let head = |k: &str| self.head.get(k).and_then(Value::as_str).unwrap_or_default();
        if head("language") != stem {
            out.push(format!(
                "`language` is “{}”, not the file's name",
                head("language")
            ));
        }
        if head("name").trim().is_empty() {
            out.push("`name` is empty: write the language's own name".into());
        }
        match head("state") {
            "automatic" => {}
            "reviewed" if head("reviewed_by").is_empty() || head("reviewed_on").is_empty() => {
                out.push("a `reviewed` file says `reviewed_by` and `reviewed_on`".into());
            }
            "reviewed" => {}
            other => out.push(format!("`state` is “{other}”: write `automatic` or `reviewed`")),
        }
        let known: BTreeMap<Key, &Phrase> = code.iter().map(|p| (p.key(), p)).collect();
        let forms = plural_rules::forms(primary(stem));
        let mut seen = BTreeSet::new();
        for e in &self.phrases {
            let en = text(e, "en");
            if !seen.insert(key_of(e)) {
                out.push(format!("“{en}” is there twice"));
            }
            let Some(p) = known.get(&key_of(e)) else {
                out.push(format!("“{en}” is no longer in the code"));
                continue;
            };
            let to = e.get("to").unwrap_or(&Value::Null);
            if to.is_object() != p.en_one.is_some() || !(to.is_string() || to.is_object()) {
                out.push(format!("“{en}”: `to` has the wrong shape"));
                continue;
            }
            let want = params(&p.en);
            for (form, t) in texts(to) {
                if t.is_empty() {
                    continue;
                }
                let place = if form.is_empty() {
                    String::new()
                } else {
                    format!(" ({form})")
                };
                if !form.is_empty() && !forms.contains(&form) {
                    out.push(format!(
                        "“{en}”{place}: {stem} has no such plural form, only {}",
                        forms.join(", ")
                    ));
                }
                if t.chars()
                    .any(|c| c.is_control() && !(c == '\n' && p.en.contains('\n')))
                {
                    out.push(format!("“{en}”{place}: a control character"));
                }
                let have = params(t);
                let list =
                    |s: Vec<&String>| s.iter().map(|x| format!("{{{x}}}")).collect::<Vec<_>>().join(" ");
                let invented: Vec<&String> = have.difference(&want).collect();
                if !invented.is_empty() {
                    out.push(format!(
                        "“{en}”{place}: {} is no parameter of the phrase",
                        list(invented)
                    ));
                }
                if p.controls && have == want && params_in_order(t) != params_in_order(&p.en) {
                    out.push(format!(
                        "“{en}”{place}: its boxes and lists are not in the order of the English"
                    ));
                }
                // the forms of one or two things may say the number in words
                let lost: Vec<&String> = want
                    .difference(&have)
                    .filter(|x| !(x.as_str() == "n" && matches!(form, "zero" | "one" | "two")))
                    .collect();
                if !lost.is_empty() {
                    out.push(format!("“{en}”{place}: {} is lost", list(lost)));
                }
            }
        }
        out
    }
}

/// An entry on one line, its keys in reading order.
fn line(e: &Value) -> String {
    let mut out = String::from("{");
    for k in ["en", "en_one", "context", "note", "to"] {
        if let Some(v) = e.get(k) {
            if out.len() > 1 {
                out.push_str(", ");
            }
            let v = match v {
                // the forms in CLDR's order, not in the alphabet's
                Value::Object(m) => {
                    let order = ["zero", "one", "two", "few", "many", "other"];
                    let mut forms: Vec<_> = m.iter().collect();
                    forms.sort_by_key(|(f, _)| order.iter().position(|o| o == f));
                    let f: Vec<String> = forms.iter().map(|(f, t)| format!("{}: {t}", json!(f))).collect();
                    format!("{{{}}}", f.join(", "))
                }
                v => v.to_string(),
            };
            out.push_str(&format!("{}: {v}", json!(k)));
        }
    }
    out.push('}');
    out
}

/// The French file: the code's French under `head`.
fn french(code: &[Phrase]) -> Catalogue {
    let mut c = Catalogue::new(FRENCH, "Français");
    c.head.insert(
        "about".into(),
        json!("Written by `cargo xtask lang` from the French in the code: propose a correction there, or in an issue."),
    );
    c.phrases = code
        .iter()
        .map(|p| {
            p.entry(match &p.fr_one {
                Some(one) => json!({"one": one, "other": p.fr}),
                None => json!(p.fr),
            })
        })
        .collect();
    c
}

fn template(code: &[Phrase]) -> Catalogue {
    let mut c = Catalogue::new("", "");
    c.head.insert(
        "about".into(),
        json!("Every phrase of the interface, written by `cargo xtask lang`. Start a language with `cargo xtask lang --new TAG NAME`; docs/dev/translating.md."),
    );
    c.phrases = code.iter().map(|p| p.entry(p.blank("en"))).collect();
    c
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let root = crate::root();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let check = args.contains(&"--check");
    let dir = root.join(DIR);
    let path = |stem: &str| dir.join(format!("{stem}.json"));
    let (code, mut errors) = collect(&sources(&root)?)?;
    match args.as_slice() {
        [] | ["--check" | "--prune"] => {}
        ["--new", tag, name] => {
            let good = tag
                .split('-')
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric()));
            if !good || path(tag).exists() {
                return Err(format!("`{tag}` is not a language tag, or has its file already"));
            }
            write(&path(tag), &Catalogue::new(tag, name).write())?;
            println!("{tag} counts with: {}", forms_said(tag));
        }
        _ => return Err("usage: cargo xtask lang [--check | --prune | --new TAG NAME]".into()),
    }
    println!("{} phrases in the code", code.len());
    let generated = [(TEMPLATE, template(&code)), (FRENCH, french(&code))];
    for (stem, want) in &generated {
        let want = want.write();
        if !check {
            write(&path(stem), &want)?;
        } else if std::fs::read_to_string(path(stem))
            .map(|s| s.replace("\r\n", "\n"))
            .ok()
            .as_ref()
            != Some(&want)
        {
            errors.push(format!(
                "{DIR}/{stem}.json does not match the code: run `cargo xtask lang`"
            ));
        }
    }
    errors.extend(term_problems(&root, &french(&code), FRENCH)?);
    let mut stems: Vec<String> = std::fs::read_dir(&dir)
        .map_err(|e| format!("{DIR}: {e}"))?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| Some(p.file_stem()?.to_string_lossy().into_owned()))
        .filter(|s| s != TEMPLATE && s != FRENCH)
        .collect();
    stems.sort();
    for stem in stems {
        let src = std::fs::read_to_string(path(&stem)).map_err(|e| format!("{stem}.json: {e}"))?;
        let mut c = match Catalogue::parse(&src) {
            Ok(c) => c,
            Err(e) => {
                errors.push(format!("{DIR}/{stem}.json: {e}"));
                continue;
            }
        };
        let (mut added, mut unused) = (0, c.unused.len());
        if !check {
            (added, unused) = c.merge(&code);
            if args.contains(&"--prune") {
                c.unused.clear();
                unused = 0;
            }
            write(&path(&stem), &c.write())?;
        }
        errors.extend(
            c.problems(&stem, &code)
                .into_iter()
                .map(|p| format!("{DIR}/{stem}.json: {p}")),
        );
        errors.extend(term_problems(&root, &c, &stem)?);
        let done = c.phrases.iter().filter(|e| translated(e)).count();
        println!(
            "  {stem}: {done} translated, {} missing, {unused} unused{}, {}",
            code.len().saturating_sub(done),
            if added > 0 {
                format!(", {added} added")
            } else {
                String::new()
            },
            c.head.get("state").and_then(Value::as_str).unwrap_or("?")
        );
    }
    if errors.is_empty() {
        println!("languages ok");
        return Ok(());
    }
    for e in &errors {
        eprintln!("  {e}");
    }
    Err(format!("{} problem(s) in the interface's phrases", errors.len()))
}

/// The phrases of `c` that say a term of its language's table another way ([`terms`]).
fn term_problems(root: &Path, c: &Catalogue, tag: &str) -> Result<Vec<String>, String> {
    let Some((table, mut errors)) = terms::Terms::read(root, tag)? else {
        return Ok(Vec::new());
    };
    let phrases = c.phrases.iter().map(|e| {
        let to = e.get("to").unwrap_or(&Value::Null);
        (
            text(e, "en"),
            text(e, "context"),
            texts(to).into_iter().map(|(_, t)| t).collect(),
        )
    });
    errors.extend(table.problems(phrases));
    Ok(errors
        .into_iter()
        .map(|p| format!("{}/{tag}.json: {p}", terms::DIR))
        .collect())
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
#[path = "lang_tests.rs"]
mod tests;
