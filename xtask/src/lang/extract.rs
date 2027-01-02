//! The interface's phrases found in the source: every English and French pair the UI crate and
//! its shells hand to `Lang::t`, `tr!` and `trn!`, or keep in tables shown through them.
//!
//! Role: find text
//!
//! It works on tokens, not on the syntax tree, because many calls sit inside `format!` and
//! `vec!`. A pair is one of:
//!
//! - `.t("en", "fr")`, `tr!(l, "en", "fr", …)`, `around!(l, "en", "fr", …)`,
//!   `trn!(l, n, ["one", "other"], ["un", "autre"], …)`;
//! - a struct's fields `en: "…", fr: "…"` (also `a11y_en`, `a11y_fr`);
//! - the arguments of a function whose parameters are named so;
//! - a bare tuple holding the two texts side by side (the `(value, EN, FR)` tables);
//! - the arms `"en" => "fr"` of a function named `…_fr`, and those of the registry's `fr`, whose
//!   English is the command's button.
//!
//! What it cannot place is reported: a French-looking text outside every pair fails the check.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use proc_macro2::{Delimiter, TokenStream, TokenTree};

/// One phrase at one place of the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub en: String,
    pub fr: String,
    /// The singular forms of a counted phrase.
    pub one: Option<(String, String)>,
    /// What the phrase is on the screen (`button`, `tooltip`), when the call says so.
    pub kind: Option<&'static str>,
    pub file: String,
    pub line: usize,
    /// The names `tr!`, `trn!` and `around!` are given.
    pub args: Option<BTreeSet<String>>,
    /// The parameters are controls that stand inside the sentence (`around!`).
    pub controls: bool,
}

/// What one pass over the sources found.
#[derive(Debug, Default)]
pub struct Extract {
    pub found: Vec<Found>,
    /// `file:line` of a text that looks French and belongs to no phrase, with the text.
    pub stray: Vec<(String, usize, String)>,
    /// Calls the extraction cannot read.
    pub errors: Vec<String>,
}

/// Tables of pairs that are not phrases of the interface, by file and constant.
const NOT_PHRASES: &[(&str, &str)] = &[
    ("engine_words.rs", "ANSWERED"),
    ("control.rs", "METHODS"),
    ("get_data.rs", "ENCODINGS"),
    ("registry.rs", "BROWSER_CHORDS"),
    ("remote.rs", "COMMAND_HEADERS"),
];

/// Functions whose parameters are the two texts but have other names: name, index of the
/// English one (the French follows).
const CALLS: &[(&str, usize)] = &[
    ("Run", 1),
    ("RunWith", 3),
    ("Heading", 0),
    // quick_dialog.rs's inputs and pq_tabs.rs's closures
    ("Value", 1),
    ("Column", 1),
    ("Date", 1),
    ("Number", 1),
    ("Text", 1),
    ("Flag", 1),
    ("title", 0),
    ("count", 1),
];

/// Second halves of pairs of code words, not of texts.
const NOT_TEXT: &[&str] = &[
    "=",
    ">",
    ">=",
    "<",
    "<=",
    "Category",
    "Columns",
    "PBIP",
    "PBIT",
    "PBIX",
    "Rows",
    "Values",
    "Y",
    "application/json",
    "backColor",
    "badColor",
    "color",
    "column",
    "column.remove",
    "column.set",
    "contrast",
    "distanceFontColor",
    "exclude",
    "fill",
    "fillColor",
    "fontColor",
    "fr",
    "goalFontColor",
    "goodColor",
    "hierarchy",
    "hierarchy.set",
    "labelColor",
    "lineColor",
    "many",
    "measure",
    "measure.remove",
    "measure.set",
    "neutralColor",
    "one",
    "spans_after",
    "spans_before",
    "target",
    "text",
    "titleColor",
];

struct Scan<'a> {
    file: &'a str,
    /// Functions of the crate with `en` and `fr` parameters: name to the indices of each pair.
    fns: &'a HashMap<String, Vec<(usize, usize)>>,
    /// The English button of each command id.
    buttons: &'a HashMap<String, String>,
    out: Extract,
    /// The literals (by position) already part of a phrase.
    used: BTreeSet<(usize, usize)>,
    /// Every literal: position and text.
    lits: BTreeMap<(usize, usize), String>,
}

fn lit(t: &TokenTree) -> Option<(String, (usize, usize))> {
    let TokenTree::Literal(l) = t else { return None };
    let s: syn::LitStr = syn::parse2(TokenStream::from(TokenTree::Literal(l.clone()))).ok()?;
    let at = l.span().start();
    Some((s.value(), (at.line, at.column)))
}

fn is_punct(t: Option<&TokenTree>, c: char) -> bool {
    matches!(t, Some(TokenTree::Punct(p)) if p.as_char() == c)
}

fn ident(t: Option<&TokenTree>) -> Option<String> {
    match t {
        Some(TokenTree::Ident(i)) => Some(i.to_string()),
        _ => None,
    }
}

/// A group's comma-separated parts.
fn parts(ts: TokenStream) -> Vec<Vec<TokenTree>> {
    let mut out = vec![Vec::new()];
    for t in ts {
        if is_punct(Some(&t), ',') {
            out.push(Vec::new());
        } else if let Some(last) = out.last_mut() {
            last.push(t);
        }
    }
    if out.last().is_some_and(Vec::is_empty) {
        out.pop();
    }
    out
}

/// The text of a part that is one literal.
fn only(part: Option<&Vec<TokenTree>>) -> Option<(String, (usize, usize))> {
    match part?.as_slice() {
        [t] => lit(t),
        _ => None,
    }
}

/// The two texts of a part `["one", "other"]`.
fn two(part: Option<&Vec<TokenTree>>) -> Option<[(String, (usize, usize)); 2]> {
    let [TokenTree::Group(g)] = part?.as_slice() else {
        return None;
    };
    let p = parts(g.stream());
    Some([only(p.first())?, only(p.get(1))?])
}

/// The functions of a source with `en` and `fr` parameters.
pub fn pair_fns(ts: TokenStream, out: &mut HashMap<String, Vec<(usize, usize)>>) {
    let toks: Vec<TokenTree> = ts.into_iter().collect();
    for (i, t) in toks.iter().enumerate() {
        if let TokenTree::Group(g) = t {
            pair_fns(g.stream(), out);
        }
        if ident(Some(t)).as_deref() != Some("fn") {
            continue;
        }
        let Some(name) = ident(toks.get(i + 1)) else {
            continue;
        };
        if name == "t" {
            continue;
        }
        let Some(TokenTree::Group(params)) = toks
            .iter()
            .skip(i + 2)
            .find(|t| matches!(t, TokenTree::Group(g) if g.delimiter() == Delimiter::Parenthesis))
        else {
            continue;
        };
        let mut names: Vec<String> = parts(params.stream())
            .iter()
            .map(|p| {
                let colon = p.iter().position(|t| is_punct(Some(t), ':')).unwrap_or(0);
                colon
                    .checked_sub(1)
                    .and_then(|k| ident(p.get(k)))
                    .unwrap_or_default()
            })
            .collect();
        // a generic parameter list's commas are not split off here: none of these functions has one
        if parts(params.stream())
            .first()
            .is_some_and(|p| p.iter().any(|t| ident(Some(t)).as_deref() == Some("self")))
            && !names.is_empty()
        {
            names.remove(0);
        }
        let pairs: Vec<(usize, usize)> = names
            .iter()
            .enumerate()
            .filter_map(|(k, n)| {
                let fr = if n == "en" {
                    "fr".to_string()
                } else {
                    format!("{}_fr", n.strip_suffix("_en")?)
                };
                Some((k, names.iter().position(|x| *x == fr)?))
            })
            .collect();
        if !pairs.is_empty() {
            out.insert(name, pairs);
        }
    }
}

/// What the enclosing calls say the phrase is on the screen.
fn kind_of(callers: &[String]) -> Option<&'static str> {
    callers.iter().rev().find_map(|c| match c.as_str() {
        "on_hover_text" | "on_disabled_hover_text" | "on_hover_ui" => Some("tooltip"),
        "button" | "small_button" | "Button" | "selectable" | "primary" | "opens_menu" | "image_and_text" => {
            Some("button")
        }
        "selectable_label" | "selectable_value" => Some("choice"),
        "checkbox" => Some("check box"),
        "radio" | "radio_value" | "RadioButton" => Some("option"),
        "menu_button" => Some("menu"),
        "hint_text" => Some("hint in an empty box"),
        "heading" => Some("heading"),
        "set_title" => Some("window title"),
        _ => None,
    })
}

/// French by its letters or its punctuation.
fn looks_french(s: &str) -> bool {
    let spaced = [" :", " ;", " ?", " !"].iter().any(|p| s.contains(p));
    s.chars().any(|c| "àâçèéêëîïôùûœÀÂÇÈÉÊÎÔÙÛŒ«»".contains(c))
        || (spaced && s.chars().filter(|c| c.is_alphabetic()).count() > 6)
}

impl Scan<'_> {
    fn add(&mut self, en: (String, (usize, usize)), fr: (String, (usize, usize)), callers: &[String]) {
        if !self.used.insert(en.1) {
            return;
        }
        self.used.insert(fr.1);
        self.out.found.push(Found {
            en: en.0,
            fr: fr.0,
            one: None,
            kind: kind_of(callers),
            file: self.file.to_string(),
            line: en.1.0,
            args: None,
            controls: false,
        });
    }

    fn call(&mut self, name: &str, g: &proc_macro2::Group, method: bool, callers: &[String]) {
        let button = ["button".to_string()];
        let p = parts(g.stream());
        let line = g.span_open().start().line;
        match name {
            "t" if method => {
                if let (Some(en), Some(fr)) = (only(p.first()), only(p.get(1))) {
                    self.add(en, fr, callers);
                } else if only(p.first()).is_some() || only(p.get(1)).is_some() {
                    self.out.errors.push(format!(
                        "{}:{line}: one text of this `.t(…)` is not a literal",
                        self.file
                    ));
                }
            }
            _ => {
                if let Some(pairs) = self.fns.get(name).cloned() {
                    for (e, f) in pairs {
                        if let (Some(en), Some(fr)) = (only(p.get(e)), only(p.get(f))) {
                            self.add(en, fr, callers);
                        }
                    }
                } else if let Some((_, e)) = CALLS.iter().find(|(n, _)| *n == name)
                    && let (Some(en), Some(fr)) = (only(p.get(*e)), only(p.get(*e + 1)))
                {
                    self.add(en, fr, if name.starts_with("Run") { &button } else { callers });
                }
            }
        }
    }

    fn mac(&mut self, name: &str, g: &proc_macro2::Group, callers: &[String]) {
        let p = parts(g.stream());
        let line = g.span_open().start().line;
        let names = |from: usize| -> BTreeSet<String> {
            p.iter().skip(from).filter_map(|a| ident(a.first())).collect()
        };
        if name != "trn" {
            let (Some(en), Some(fr)) = (only(p.get(1)), only(p.get(2))) else {
                self.out.errors.push(format!(
                    "{}:{line}: `{name}!` takes a language and two literals",
                    self.file
                ));
                return;
            };
            self.add(en, fr, callers);
            if let Some(f) = self.out.found.last_mut() {
                f.args = Some(names(3));
                f.controls = name == "around";
            }
        } else {
            let (Some([one, en]), Some([un, fr])) = (two(p.get(2)), two(p.get(3))) else {
                self.out.errors.push(format!(
                    "{}:{line}: `trn!` takes a language, a count and two pairs of literals",
                    self.file
                ));
                return;
            };
            self.used.insert(one.1);
            self.used.insert(un.1);
            self.add(en, fr, callers);
            if let Some(f) = self.out.found.last_mut() {
                f.one = Some((one.0, un.0));
                let mut a = names(4);
                a.insert("n".into());
                f.args = Some(a);
            }
        }
    }

    /// The arms `"en" => "fr"` (or, in the registry, `"command.id" => "fr"`) of a function's body.
    fn arms(&mut self, body: TokenStream, registry: bool, kind: &'static str) {
        let toks: Vec<TokenTree> = body.into_iter().collect();
        for (i, t) in toks.iter().enumerate() {
            if let TokenTree::Group(g) = t {
                self.arms(g.stream(), registry, kind);
            }
            if !is_punct(toks.get(i + 1), '=') || !is_punct(toks.get(i + 2), '>') {
                continue;
            }
            let (Some(mut en), Some(fr)) = (lit(t), toks.get(i + 3).and_then(lit)) else {
                continue;
            };
            if registry {
                let Some(button) = self.buttons.get(&en.0) else {
                    self.out
                        .errors
                        .push(format!("{}:{}: no command `{}`", self.file, en.1.0, en.0));
                    continue;
                };
                en.0.clone_from(button);
            }
            self.add(en, fr, &[]);
            if let Some(f) = self.out.found.last_mut() {
                f.kind = Some(kind);
            }
        }
    }

    /// The texts of a bare tuple: the last two literals side by side.
    fn tuple(&mut self, g: &proc_macro2::Group, table: Option<&str>, callers: &[String]) {
        let p = parts(g.stream());
        let l: Vec<_> = p.iter().map(|x| only(Some(x))).collect();
        let first = |k: usize| Some((l.get(k)?.clone()?, l.get(k + 1)?.clone()?));
        let code = |s: &str| NOT_TEXT.contains(&s);
        let pair = if table == Some("TEMPLATES") && l.len() == 3 && self.file.ends_with("viscalc_dialog.rs") {
            first(0)
        } else {
            (0..l.len()).rev().find_map(first)
        };
        if let Some((en, fr)) = pair.filter(|(_, fr)| !code(&fr.0)) {
            self.add(en, fr, callers);
        }
    }

    fn walk(&mut self, ts: TokenStream, table: Option<&str>, callers: &[String]) {
        let toks: Vec<TokenTree> = ts.into_iter().collect();
        let mut table = table.map(str::to_string);
        let mut i = 0;
        while let Some(t) = toks.get(i) {
            let prev = i.checked_sub(1).and_then(|k| toks.get(k));
            match t {
                TokenTree::Punct(p) if p.as_char() == '#' => {
                    // an attribute (or a doc comment); `#[cfg(test)]` leaves out the item it stands on
                    let bang = usize::from(is_punct(toks.get(i + 1), '!'));
                    if let Some(TokenTree::Group(a)) = toks.get(i + 1 + bang) {
                        let text = a.stream().to_string().replace(' ', "");
                        i += 2 + bang;
                        if text == "cfg(test)" {
                            while let Some(t) = toks.get(i) {
                                i += 1;
                                let end = is_punct(Some(t), ';')
                                    || matches!(t, TokenTree::Group(g) if g.delimiter() == Delimiter::Brace);
                                if end {
                                    break;
                                }
                            }
                        }
                        continue;
                    }
                }
                TokenTree::Ident(id) if id == "const" || id == "static" => {
                    table = ident(toks.get(i + 1)).or(table);
                }
                TokenTree::Punct(p) if p.as_char() == ';' => table = None,
                TokenTree::Ident(id) if id == "fn" => {
                    let name = ident(toks.get(i + 1)).unwrap_or_default();
                    let registry = name == "fr" && self.file.ends_with("registry.rs");
                    if registry || name.ends_with("_fr") {
                        let body = toks.iter().skip(i).find_map(|t| match t {
                            TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => Some(g.stream()),
                            _ => None,
                        });
                        let kind = if registry {
                            "button"
                        } else if name == "group_fr" {
                            "ribbon group"
                        } else {
                            "heading"
                        };
                        self.arms(body.unwrap_or_default(), registry, kind);
                    }
                }
                // `en: "…", fr: "…"`
                TokenTree::Ident(id)
                    if (id == "en" || id.to_string().ends_with("_en")) && is_punct(toks.get(i + 1), ':') =>
                {
                    let want = format!("{}fr", id.to_string().trim_end_matches("en"));
                    if let Some(en) = toks.get(i + 2).and_then(lit)
                        && is_punct(toks.get(i + 3), ',')
                        && ident(toks.get(i + 4)).as_deref() == Some(want.as_str())
                        && let Some(fr) = toks.get(i + 6).and_then(lit)
                    {
                        self.add(en, fr, callers);
                    }
                }
                TokenTree::Literal(_) => {
                    if let Some((s, at)) = lit(t) {
                        self.lits.insert(at, s);
                    }
                }
                TokenTree::Group(g) => {
                    let mut inner = callers.to_vec();
                    let skipped = table
                        .as_deref()
                        .is_some_and(|x| NOT_PHRASES.iter().any(|(f, n)| self.file.ends_with(f) && *n == x));
                    if g.delimiter() == Delimiter::Parenthesis && !skipped {
                        let bang = is_punct(prev, '!');
                        let name = if bang {
                            ident(i.checked_sub(2).and_then(|k| toks.get(k)))
                        } else {
                            ident(prev)
                        };
                        match name.filter(|n| {
                            !matches!(n.as_str(), "in" | "return" | "match" | "if" | "else" | "let")
                        }) {
                            Some(n) if bang => {
                                if matches!(n.as_str(), "tr" | "trn" | "around") {
                                    self.mac(&n, g, callers);
                                }
                            }
                            Some(n) => {
                                let method = is_punct(i.checked_sub(2).and_then(|k| toks.get(k)), '.');
                                self.call(&n, g, method, callers);
                                // `egui::Button::new(…)` is a Button
                                let owner = (i >= 4 && is_punct(toks.get(i - 2), ':'))
                                    .then(|| ident(toks.get(i - 4)))
                                    .flatten();
                                inner.push(owner.filter(|_| n == "new").unwrap_or(n));
                            }
                            None if !is_punct(prev, '>')
                                || prev.is_none()
                                || is_punct(i.checked_sub(2).and_then(|k| toks.get(k)), '=') =>
                            {
                                self.tuple(g, table.as_deref(), callers);
                            }
                            None => {}
                        }
                    }
                    if !skipped {
                        self.walk(g.stream(), table.as_deref(), &inner);
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

/// The button's text of each command, from the registry's table.
pub fn buttons(src: &str) -> Result<HashMap<String, String>, String> {
    fn walk(ts: TokenStream, id: &mut String, out: &mut HashMap<String, String>) {
        let toks: Vec<TokenTree> = ts.into_iter().collect();
        for (i, t) in toks.iter().enumerate() {
            if let TokenTree::Group(g) = t {
                walk(g.stream(), id, out);
            }
            if let (Some(k), true, Some((v, _))) = (
                ident(Some(t)),
                is_punct(toks.get(i + 1), ':'),
                toks.get(i + 2).and_then(lit),
            ) {
                if k == "id" {
                    *id = v;
                } else if k == "button" {
                    out.insert(id.clone(), v);
                }
            }
        }
    }
    let mut out = HashMap::new();
    walk(
        src.parse().map_err(|e| format!("registry_table.rs: {e}"))?,
        &mut String::new(),
        &mut out,
    );
    Ok(out)
}

/// The phrases of one source.
pub fn scan(
    file: &str,
    src: &str,
    fns: &HashMap<String, Vec<(usize, usize)>>,
    buttons: &HashMap<String, String>,
) -> Result<Extract, String> {
    // the engine's own words (parameter docs), shown to agents
    if file.ends_with("registry_table.rs") {
        return Ok(Extract::default());
    }
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let ts: TokenStream = src.parse().map_err(|e| format!("{file}: {e}"))?;
    let mut s = Scan {
        file,
        fns,
        buttons,
        out: Extract::default(),
        used: BTreeSet::new(),
        lits: BTreeMap::new(),
    };
    s.walk(ts, None, &[]);
    for (at, text) in &s.lits {
        if !s.used.contains(at) && looks_french(text) {
            s.out.stray.push((file.to_string(), at.0, text.clone()));
        }
    }
    Ok(s.out)
}
