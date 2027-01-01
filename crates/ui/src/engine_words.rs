//! The engine's messages in the window's language (docs/dev/translating.md, "The engine's messages").
//!
//! The engine, the command line and MCP speak English. The window knows the engine's sentences by
//! their English ([`crate::engine_phrases::SAID`]): a message that follows one is said in the
//! window's language, its names as they are and its numbers as the language writes them. One that
//! follows none is shown as the engine wrote it, so a sentence reworded in the engine is never lost.
//!
//! A phrase's parameters say what they hold by their name:
//!
//! - `{n}`, `{n2}`, `{max}`: a number;
//! - `{at}`: a line and a column, `1:5`;
//! - `{why}`: another message of the engine, which must be known too, else the whole stays English;
//! - `{detail}`, `{…_detail}`: another message, or words of a server or of the system, kept when not
//!   known;
//! - `{function}`, `{path}`, `{product}`, `{type}`: kept as it is, and no longer than one can be;
//! - any other name: a name, a path, a value, kept as it is.
//!
//! Role: describe error (ui)

use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;

use crate::engine_phrases::SAID;
use crate::i18n::{Lang, fill, grouped};

/// Longest message looked at; a longer one repeats a text of its file.
const MAX_MESSAGE: usize = 4_000;
/// Messages inside one another, at most.
const MAX_DEPTH: usize = 12;
/// Work on one message, in places tried: a hostile name costs no more.
const MAX_STEPS: usize = 20_000;
/// Messages whose words are kept, at most.
const MAX_KEPT: usize = 2_000;

/// Refusals a window answers with a question or words of its own, by the command that gives them
/// (`""`: any): they reach it as the engine wrote them.
const ANSWERED: &[(&str, &str)] = &[
    ("", crate::actions::CHANGED_SINCE),
    ("", crate::dax_query::CANCELLED),
    ("file.save", crate::other_program::CHANGED),
    ("file.save", crate::other_program::CONFLICT),
    ("file.take_changes", "unsaved edits: "),
    ("model.refresh", crate::data_age::REFUSED),
    ("model.refresh", crate::file_access::REFUSED[0]),
    ("model.refresh", crate::file_access::REFUSED[1]),
    ("model.refresh", crate::source_settings::NO_CREDENTIAL),
    ("model.refresh", crate::large_results::TOO_LARGE),
    ("source.load", crate::large_results::TOO_LARGE),
    ("query.preview", crate::file_access::REFUSED[0]),
    ("query.preview", crate::file_access::REFUSED[1]),
    ("query.preview", crate::large_results::TOO_LARGE),
];

/// A phrase cut at its parameters: the text before the first, then each with the text after it.
struct Pattern {
    en: &'static str,
    fr: &'static str,
    start: &'static str,
    rest: Vec<(&'static str, &'static str)>,
}

impl Pattern {
    fn cut((en, fr): (&'static str, &'static str)) -> Pattern {
        let mut parts = en.split('{');
        let start = parts.next().unwrap_or_default();
        let rest = parts.filter_map(|p| p.split_once('}')).collect();
        Pattern { en, fr, start, rest }
    }

    /// The letters that are the phrase's own.
    fn own(&self) -> usize {
        self.rest
            .iter()
            .fold(self.start.len(), |n, (_, text)| n.saturating_add(text.len()))
    }
}

/// The phrases, the most precise first.
fn patterns() -> &'static [Pattern] {
    static CUT: OnceLock<Vec<Pattern>> = OnceLock::new();
    CUT.get_or_init(|| {
        let mut all: Vec<Pattern> = SAID.iter().copied().map(Pattern::cut).collect();
        all.sort_by_key(|p| Reverse(p.own()));
        all
    })
}

/// The number `s` writes, as the engine does: digits, and a point before its decimals.
fn is_number(s: &str) -> bool {
    let digits = |t: &str| !t.is_empty() && t.len() <= 18 && t.bytes().all(|b| b.is_ascii_digit());
    match s.split_once('.') {
        Some((whole, decimals)) => digits(whole) && digits(decimals),
        None => digits(s),
    }
}

/// A line and a column (`1:5`).
fn is_place(s: &str) -> bool {
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    s.split_once(':')
        .is_some_and(|(line, column)| digits(line) && digits(column))
}

/// What a parameter holds, by its name.
#[derive(Clone, Copy, PartialEq)]
enum Holds {
    Number,
    Place,
    Message,
    /// A message, or words nobody here knows.
    Words,
    /// One word: a function.
    Word,
    /// A path, a product or a type: what stands after a colon or in brackets is no part of it.
    Alone,
    AsItIs,
}

fn holds(name: &str) -> Holds {
    match name {
        "n" | "n2" | "max" => Holds::Number,
        "at" => Holds::Place,
        "why" => Holds::Message,
        "function" => Holds::Word,
        "path" | "product" | "type" => Holds::Alone,
        _ if name.ends_with("detail") => Holds::Words,
        _ => Holds::AsItIs,
    }
}

fn number(s: &str, l: Lang) -> String {
    let (whole, decimals) = s.split_once('.').unwrap_or((s, ""));
    let whole = whole
        .parse()
        .map_or_else(|_| whole.to_string(), |n| grouped(n, l));
    if decimals.is_empty() {
        whole
    } else {
        format!("{whole}{}{decimals}", l.separators().1)
    }
}

/// The values of `rest`'s parameters in `text`, the first that fit. A name between backquotes holds
/// none.
fn values<'m>(
    rest: &[(&'static str, &'static str)],
    text: &'m str,
    quoted: bool,
    steps: &mut usize,
) -> Option<Vec<(&'static str, &'m str)>> {
    let Some(((name, after), more)) = rest.split_first() else {
        return text.is_empty().then(Vec::new);
    };
    let fits = |v: &str| {
        !v.is_empty()
            && !(quoted && after.starts_with('`') && v.contains('`'))
            && match holds(name) {
                Holds::Number => is_number(v),
                Holds::Place => is_place(v),
                Holds::Word => !v.contains(' '),
                Holds::Alone => !v.contains(": ") && !v.contains(" ("),
                Holds::Message | Holds::Words | Holds::AsItIs => true,
            }
    };
    if after.is_empty() {
        return (more.is_empty() && fits(text)).then(|| vec![(*name, text)]);
    }
    for (at, _) in text.match_indices(after) {
        *steps = steps.checked_sub(1)?;
        let value = text.get(..at)?;
        if !fits(value) {
            continue;
        }
        let tail = text.get(at.checked_add(after.len())?..)?;
        if let Some(mut found) = values(more, tail, after.ends_with('`'), steps) {
            found.insert(0, (*name, value));
            return Some(found);
        }
    }
    None
}

/// `text` said by a phrase.
fn by_phrase(l: Lang, text: &str, depth: usize, steps: &mut usize) -> Option<String> {
    'phrases: for p in patterns() {
        *steps = steps.checked_sub(1)?;
        let Some(tail) = text.strip_prefix(p.start) else {
            continue;
        };
        let to = l.t(p.en, p.fr);
        if to == p.en {
            continue;
        }
        let Some(found) = values(&p.rest, tail, p.start.ends_with('`'), steps) else {
            continue;
        };
        let mut shown = Vec::with_capacity(found.len());
        for (name, value) in found {
            let said = match holds(name) {
                Holds::Number => number(value, l),
                Holds::Message | Holds::Words => match known(l, value, depth.saturating_add(1), steps) {
                    Some(said) => said,
                    None if holds(name) == Holds::Words => value.to_string(),
                    None => continue 'phrases,
                },
                Holds::Place | Holds::Word | Holds::Alone | Holds::AsItIs => value.to_string(),
            };
            shown.push((name, said));
        }
        let args: Vec<(&str, &dyn Display)> = shown.iter().map(|(n, v)| (*n, v as &dyn Display)).collect();
        return Some(fill(to, &args));
    }
    None
}

/// The start of a message that says what it is about, a path or a word: `C:\\a.pbix: `, `1:5: `.
fn about(text: &str) -> Option<(&str, &str)> {
    text.match_indices(": ").take(4).find_map(|(at, mark)| {
        let what = text.get(..at)?;
        let name = !what.is_empty() && (!what.contains(' ') || what.contains(['/', '\\']));
        name.then_some((what, text.get(at.checked_add(mark.len())?..)?))
    })
}

/// A message and the code a list of DAX errors puts after it (` [unknown-column]`).
fn coded(text: &str) -> Option<(&str, &str)> {
    let at = text.rfind(" [")?;
    let (message, code) = text.split_at_checked(at)?;
    let id = code.strip_prefix(" [")?.strip_suffix(']')?;
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')).then_some((message, code))
}

/// The first of several DAX errors, what stands between, and the others: `… [code], 1:5: …`.
fn listed(text: &str) -> Option<(&str, &str, &str)> {
    ["], ", "]; "].iter().find_map(|mark| {
        text.match_indices(mark).find_map(|(at, _)| {
            let after = at.checked_add(1)?;
            let (first, rest) = (text.get(..after)?, text.get(after.checked_add(2)?..)?);
            let more = coded(first).is_some() && is_place(rest.split_once(": ")?.0);
            more.then_some((first, text.get(after..after.checked_add(2)?)?, rest))
        })
    })
}

fn known(l: Lang, text: &str, depth: usize, steps: &mut usize) -> Option<String> {
    if depth >= MAX_DEPTH || *steps == 0 {
        return None;
    }
    let deeper = depth.saturating_add(1);
    if let Some((first, between, rest)) = listed(text)
        && let Some(first) = known(l, first, deeper, steps)
        && let Some(rest) = known(l, rest, deeper, steps)
    {
        return Some(format!("{first}{between}{rest}"));
    }
    if let Some((message, code)) = coded(text)
        && let Some(message) = known(l, message, deeper, steps)
    {
        return Some(format!("{message}{code}"));
    }
    if let Some(said) = by_phrase(l, text, depth, steps) {
        return Some(said);
    }
    // why a command is not possible now, which its button says too
    let reason = crate::registry::reason_text(text, l);
    if reason != text {
        return Some(reason);
    }
    let (what, rest) = about(text)?;
    Some(format!("{what}: {}", known(l, rest, deeper, steps)?))
}

/// The engine's message `e` in language `l`, as it is when no phrase says it. The lines after the
/// first (the step an M error is about, a hint) are said one by one.
pub(crate) fn said(l: Lang, e: &str) -> Cow<'_, str> {
    if l == Lang::En || e.len() > MAX_MESSAGE {
        return Cow::Borrowed(e);
    }
    // a list of findings asks for the same ones at every frame
    type Kept = (Lang, HashMap<String, Option<String>>);
    thread_local! {
        static KEPT: RefCell<Kept> = RefCell::new((Lang::En, HashMap::new()));
    }
    KEPT.with_borrow_mut(|(of, kept)| {
        if *of != l || kept.len() >= MAX_KEPT {
            kept.clear();
            *of = l;
        }
        if let Some(said) = kept.get(e) {
            return said.clone().map_or(Cow::Borrowed(e), Cow::Owned);
        }
        let said = looked_up(l, e);
        // (the browser's phrases of a language come after the window)
        if said.is_some() || !matches!(l, Lang::File(_)) || !l.letters().is_empty() {
            kept.insert(e.to_string(), said.clone());
        }
        said.map_or(Cow::Borrowed(e), Cow::Owned)
    })
}

/// The engine's message `e` in place of a visual's values, in the language of tag `lang`
/// (`bicraft_render::RenderOptions::engine_words`).
pub(crate) fn in_visual(lang: &str, e: &str) -> String {
    said(Lang::from_tag(lang), e).into_owned()
}

fn looked_up(l: Lang, e: &str) -> Option<String> {
    let mut steps = MAX_STEPS;
    let mut lines = e.split('\n');
    let mut out = known(l, lines.next()?, 0, &mut steps)?;
    for line in lines {
        out.push('\n');
        out.push_str(&known(l, line, 0, &mut steps).unwrap_or_else(|| line.to_string()));
    }
    Some(out)
}

/// The refusal `e` of command `id` in language `l`; as the engine wrote it when the window answers
/// it itself.
pub(crate) fn refusal(l: Lang, id: &str, e: String) -> String {
    let answered = |(of, words): &(&str, &str)| (of.is_empty() || *of == id) && e.contains(words);
    if ANSWERED.iter().any(answered) {
        return e;
    }
    said(l, &e).into_owned()
}
