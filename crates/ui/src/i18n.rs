//! The app's own words. English and French are written side by side in the code (`l.t("Open",
//! "Ouvrir")`); every other language is a file of `crates/ui/lang/` whose keys are the English
//! phrases (docs/dev/translating.md), compiled in by `build.rs` and read on first use. A phrase a file
//! does not translate shows in English. `cargo xtask lang` collects the phrases into the files.
//!
//! The text inside visuals (auto titles, "(Blank)", "Total", slicer words) comes from the
//! snapshot in the session's UI language (`docs/dev/interface.md`, "Language of the texts in a visual"), as in the
//! viewer; this is only the chrome.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::{Mutex, OnceLock, PoisonError};

use bicraft_locale::Locale;

use crate::plural_rules;

/// The tag of the pseudo-language: English made longer, accented and bracketed, to see which
/// labels a long language clips and which texts are in no catalogue (BCP 47's private `qps`).
pub const PSEUDO: &str = "qps-ploc";

/// Languages written from right to left: their files can be filled, and are offered once the window
/// is laid out from right to left too (docs/gaps.md G257).
const RIGHT_TO_LEFT: [&str; 4] = ["ar", "fa", "he", "ur"];

/// Languages whose letters come from a font of the system or of the server ([`crate::faces`]).
const FOUND_FONT: [&str; 4] = ["ja", "ko", "th", "zh"];

/// The chrome's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Fr,
    /// A catalogue file, by its place in [`FILES`].
    File(u8),
    Pseudo,
}

/// A catalogue file as `build.rs` compiles it.
struct File {
    tag: &'static str,
    /// The language's own name.
    name: &'static str,
    /// A native speaker has read it.
    reviewed: bool,
    /// It has phrases.
    translated: bool,
    /// The name of its phrases as a part the browser app loads ([`crate::parts`]).
    part: &'static str,
    /// English, context, plural form and text, between U+001F; U+001E after each. `None`: not
    /// loaded yet (the browser).
    phrases: fn() -> Option<&'static [u8]>,
}

include!(concat!(env!("OUT_DIR"), "/languages.rs"));

type Phrases = HashMap<(&'static str, &'static str, &'static str), &'static str>;

/// The text of each file and its phrases, read when the language is first used.
static READ: [OnceLock<(&'static str, Phrases)>; FILES.len()] = [const { OnceLock::new() }; FILES.len()];

/// [`READ`] of file `i`; `None` until its phrases are here.
fn words(i: u8) -> Option<&'static (&'static str, Phrases)> {
    let i = usize::from(i);
    let kept = READ.get(i)?;
    if let Some(w) = kept.get() {
        return Some(w);
    }
    let text = std::str::from_utf8((FILES.get(i)?.phrases)()?).unwrap_or_default();
    Some(kept.get_or_init(|| (text, read(text))))
}

fn read(text: &'static str) -> Phrases {
    text.split('\u{1e}')
        .filter_map(|line| {
            let mut f = line.split('\u{1f}');
            Some(((f.next()?, f.next()?, f.next()?), f.next()?))
        })
        .collect()
}

impl Lang {
    /// The languages the app offers: English, French, then the files that translate something the
    /// window can write.
    pub fn all() -> Vec<Lang> {
        let files = FILES
            .iter()
            .enumerate()
            .filter(|(_, f)| f.translated && !RIGHT_TO_LEFT.contains(&primary(f.tag)))
            .filter_map(|(i, _)| u8::try_from(i).ok().map(Lang::File));
        [Lang::En, Lang::Fr].into_iter().chain(files).collect()
    }

    /// The offered language that `tag` names (`fr`, `fr-CA`, `pt_BR`): the same tag, else the same
    /// language in the same script (`de-AT` reads the `de` file, `zh-TW` not the `zh-Hans` one).
    pub fn find(tag: &str) -> Option<Lang> {
        let tag = tag.trim().replace('_', "-");
        if tag.eq_ignore_ascii_case(PSEUDO) {
            return Some(Lang::Pseudo);
        }
        let all = Lang::all();
        all.iter()
            .find(|l| l.tag().eq_ignore_ascii_case(&tag))
            .or_else(|| all.iter().find(|l| same_language(l.tag(), &tag)))
            .copied()
    }

    /// [`Lang::find`], English when no language matches.
    pub fn from_tag(tag: &str) -> Lang {
        Lang::find(tag).unwrap_or(Lang::En)
    }

    fn file(self) -> Option<&'static File> {
        match self {
            Lang::File(i) => FILES.get(usize::from(i)),
            _ => None,
        }
    }

    /// Whether the bundled fonts lack its letters.
    pub(crate) fn needs_face(self) -> bool {
        FOUND_FONT.contains(&primary(self.tag()))
    }

    /// The language of file `tag`, offered or not.
    #[cfg(test)]
    pub(crate) fn of_file(tag: &str) -> Lang {
        let i = FILES.iter().position(|f| f.tag == tag).unwrap();
        Lang::File(u8::try_from(i).unwrap())
    }

    /// Every text of its file (none before it is loaded).
    pub(crate) fn letters(self) -> &'static str {
        match self {
            Lang::File(i) => words(i).map_or("", |w| w.0),
            _ => "",
        }
    }

    /// The part that holds its phrases ([`crate::parts`]).
    pub(crate) fn part(self) -> Option<&'static str> {
        self.file().map(|f| f.part)
    }

    /// Its BCP 47 tag.
    pub fn tag(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Fr => "fr",
            Lang::Pseudo => PSEUDO,
            Lang::File(_) => self.file().map_or("en", |f| f.tag),
        }
    }

    /// Its own name (`Deutsch`).
    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Fr => "Français",
            Lang::Pseudo => "Pseudo",
            Lang::File(_) => self.file().map_or("English", |f| f.name),
        }
    }

    /// Whether a speaker of the language has read all its phrases (not yet the French).
    pub fn reviewed(self) -> bool {
        self == Lang::En || self.file().is_some_and(|f| f.reviewed)
    }

    fn lookup(self, en: &str, fr: &str, form: &str) -> Option<&'static str> {
        let Lang::File(i) = self else { return None };
        let map = &words(i)?.1;
        // an English phrase with two meanings is told apart by its context
        map.get(&(en, "", form))
            .or_else(|| map.get(&(en, meaning(fr).1, form)))
            .copied()
    }

    /// The phrase in this language. When two meanings of `en` have the same French too, one of them
    /// says which it is after `##`: `l.t("Square", "Carré##power of 2")` shows `Carré`.
    pub fn t<'a>(self, en: &'a str, fr: &'a str) -> &'a str {
        match self {
            Lang::En => en,
            Lang::Fr => meaning(fr).0,
            Lang::File(_) => self.lookup(en, fr, "").unwrap_or(en),
            Lang::Pseudo => pseudo(en),
        }
    }

    /// The form of a counted phrase for `n` things: `en` and `fr` hold the singular and the plural,
    /// a file the forms its language has ([`plural_rules`]).
    pub fn plural<'a>(self, n: u64, en: [&'a str; 2], fr: [&'a str; 2]) -> &'a str {
        let of = |[one, other]: [&'a str; 2], single: bool| if single { one } else { other };
        let english = of(en, n == 1);
        match self {
            Lang::En => english,
            Lang::Fr => of(fr, n < 2),
            Lang::Pseudo => pseudo(english),
            Lang::File(_) => {
                let get = |form| self.lookup(en[1], fr[1], form);
                get(plural_rules::form(primary(self.tag()), n))
                    .or_else(|| get("other"))
                    .unwrap_or(english)
            }
        }
    }

    /// A number written with a point, with the language's decimal mark in its place.
    pub fn decimals(self, n: String) -> String {
        match self.separators().1 {
            '.' => n,
            mark => n.replace('.', mark.encode_utf8(&mut [0; 4])),
        }
    }

    /// The marks of a number on the screen: thousands, decimals.
    pub fn separators(self) -> (char, char) {
        match self {
            Lang::En | Lang::Pseudo => (',', '.'),
            Lang::Fr => (' ', ','),
            Lang::File(_) => {
                let d = &Locale::get(self.tag()).display;
                (d.group, d.decimal)
            }
        }
    }
}

/// A French text and the context that tells its phrase's meaning apart in the files: the words
/// after `##`, else the French itself.
fn meaning(fr: &str) -> (&str, &str) {
    fr.split_once("##").unwrap_or((fr, fr))
}

fn primary(tag: &str) -> &str {
    tag.split('-').next().unwrap_or(tag)
}

/// Whether a file written for `have` serves someone who reads `want`.
fn same_language(have: &str, want: &str) -> bool {
    let script = |t: &str| {
        let mut parts = t.split('-').map(str::to_ascii_lowercase);
        let lang = parts.next().unwrap_or_default();
        // Chinese is written in two scripts, which a region implies
        let traditional = lang == "zh" && parts.any(|p| matches!(p.as_str(), "hant" | "tw" | "hk" | "mo"));
        (lang, traditional)
    };
    script(have) == script(want)
}

/// `text` as the pseudo-language shows it. Each phrase is kept for the life of the app: there are
/// as many as the interface has.
fn pseudo(text: &str) -> &'static str {
    static MADE: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut made = MADE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(p) = made.get(text) {
        return p;
    }
    let mut out = String::from("[");
    let mut param = false;
    for c in text.chars() {
        param = (param || c == '{') && c != '}';
        out.push(if param {
            c
        } else {
            match c {
                'a' => 'á',
                'e' => 'é',
                'i' => 'í',
                'o' => 'ö',
                'u' => 'ü',
                'A' => 'Å',
                'E' => 'É',
                'O' => 'Ø',
                'U' => 'Û',
                'n' => 'ñ',
                'c' => 'ç',
                c => c,
            }
        });
    }
    // about a third longer, as German is
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    out.extend(std::iter::repeat_n('~', letters.div_ceil(3)));
    out.push(']');
    let kept: &'static str = Box::leak(out.into_boxed_str());
    made.insert(text.to_string(), kept);
    kept
}

/// `phrase` with each `{name}` replaced by its value ([`tr!`], [`trn!`]).
pub fn fill(phrase: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(phrase.len() + 16);
    let mut rest = phrase;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let found = after
            .split_once('}')
            .and_then(|(name, tail)| Some((args.iter().find(|a| a.0 == name)?.1, tail)));
        if let Some((value, tail)) = found {
            out.push_str(&value.to_string());
            rest = tail;
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// The texts around the controls of a sentence ([`around!`]): the one before each of `controls`,
/// without the spaces that touch the control, then the one after the last, as written. A `phrase`
/// that lost a control or changed their order gives the English.
pub fn cut_at<'a, const N: usize>(
    phrase: &'a str,
    en: &'a str,
    controls: [&str; N],
) -> ([&'a str; N], &'a str) {
    let cut = |mut rest: &'a str| {
        let mut before = [""; N];
        for (text, control) in before.iter_mut().zip(controls) {
            let (b, after) = rest.split_once(control)?;
            *text = b.trim();
            rest = after;
        }
        Some((before, rest))
    };
    cut(phrase).or_else(|| cut(en)).unwrap_or(([""; N], en))
}

/// `n` with its thousands grouped (`100,000`, `100 000` in French).
pub fn grouped(n: u64, l: Lang) -> String {
    let digits = n.to_string();
    let sep = l.separators().0;
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(sep);
        }
        out.push(ch);
    }
    out
}

/// A count [`trn!`] takes.
pub trait Count {
    fn count(&self) -> u64;
}

impl Count for usize {
    fn count(&self) -> u64 {
        u64::try_from(*self).unwrap_or(u64::MAX)
    }
}

impl Count for u64 {
    fn count(&self) -> u64 {
        *self
    }
}

impl Count for u32 {
    fn count(&self) -> u64 {
        u64::from(*self)
    }
}

impl<T: Count + ?Sized> Count for &T {
    fn count(&self) -> u64 {
        (**self).count()
    }
}

/// The phrase with its parameters in language `$l`: `tr!(l, "Close {name}", "Fermer {name}",
/// name)`, or `name = q.name`. A whole phrase, never glued pieces: another language puts the
/// parameters in another order.
macro_rules! tr {
    ($l:expr, $en:literal, $fr:literal $(, $name:ident $(= $value:expr)?)* $(,)?) => {
        $crate::i18n::fill(
            $l.t($en, $fr),
            &[$((stringify!($name), &$crate::i18n::arg!($name $(= $value)?) as &dyn std::fmt::Display)),*],
        )
    };
}

/// The phrase that counts `$n` things, with `{n}` (its thousands grouped) and its other parameters:
/// `trn!(l, rows.len(), ["{n} row", "{n} rows"], ["{n} ligne", "{n} lignes"])`.
macro_rules! trn {
    ($l:expr, $n:expr, [$one:literal, $en:literal], [$un:literal, $fr:literal]
     $(, $name:ident $(= $value:expr)?)* $(,)?) => {{
        let counted = $crate::i18n::Count::count(&$n);
        $crate::i18n::fill(
            $l.plural(counted, [$one, $en], [$un, $fr]),
            &[
                $((stringify!($name), &$crate::i18n::arg!($name $(= $value)?) as &dyn std::fmt::Display),)*
                ("n", &$crate::i18n::grouped(counted, $l) as &dyn std::fmt::Display),
            ],
        )
    }};
}

/// The texts around the controls that stand inside a sentence, each written `{name}` in it:
/// `let ([every], min) = around!(l, "Every {n} min", "Toutes les {n} min", n);` gives `Every` and
/// ` min`. Draw every text, even where the English has none: another language may need it.
macro_rules! around {
    ($l:expr, $en:literal, $fr:literal, $($name:ident),+ $(,)?) => {
        $crate::i18n::cut_at($l.t($en, $fr), $en, [$(concat!("{", stringify!($name), "}")),+])
    };
}

macro_rules! arg {
    ($name:ident = $value:expr) => {
        $value
    };
    ($name:ident) => {
        $name
    };
}

pub(crate) use {arg, around, tr, trn};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags() {
        assert_eq!(Lang::from_tag("fr-FR"), Lang::Fr);
        assert_eq!(Lang::from_tag("FR_ca"), Lang::Fr);
        assert_eq!(Lang::from_tag("en-US"), Lang::En);
        assert_eq!(Lang::from_tag(""), Lang::En);
        assert_eq!(Lang::Fr.t("Open", "Ouvrir"), "Ouvrir");
        assert!(same_language("de", "de-AT") && same_language("zh-Hans", "zh-CN"));
        assert!(!same_language("zh-Hans", "zh-TW") && !same_language("de", "da"));
    }

    #[test]
    fn parameters_take_the_order_of_the_phrase() {
        let (name, k) = ("Sales", 3);
        assert_eq!(
            tr!(
                Lang::En,
                "{name} in {place}",
                "{place} : {name}",
                name,
                place = k + 1
            ),
            "Sales in 4"
        );
        assert_eq!(
            tr!(
                Lang::Fr,
                "{name} in {place}",
                "{place} : {name}",
                name,
                place = k + 1
            ),
            "4 : Sales"
        );
        // a value that looks like a parameter is not one, and an unknown one stays readable
        assert_eq!(fill("{a} {b} {", &[("a", &"{b}")]), "{b} {b} {");
    }

    #[test]
    fn counts_follow_the_language() {
        let rows = |l: Lang, n: usize| trn!(l, n, ["{n} row", "{n} rows"], ["{n} ligne", "{n} lignes"]);
        assert_eq!([rows(Lang::En, 0), rows(Lang::En, 1)], ["0 rows", "1 row"]);
        assert_eq!([rows(Lang::Fr, 0), rows(Lang::Fr, 2)], ["0 ligne", "2 lignes"]);
        for lang in ["ar", "de", "fr", "ja", "pl", "pt", "ru", "cs", "he", "ro", "hr"] {
            for n in (0..130).chain([1_000_000, u64::MAX]) {
                let f = plural_rules::form(lang, n);
                assert!(plural_rules::forms(lang).contains(&f), "{lang} {n}: {f}");
            }
        }
        assert_eq!(plural_rules::form("ru", 21), plural_rules::form("ru", 1));
        assert_ne!(plural_rules::form("ru", 11), plural_rules::form("ru", 1));
    }

    #[test]
    fn a_catalogue_translates_by_meaning_and_form() {
        let map = read(
            "Group\u{1f}Groupe\u{1f}\u{1f}Gruppe\u{1e}Group\u{1f}Grouper\u{1f}\u{1f}Gruppieren\u{1e}{n} rows\u{1f}\u{1f}one\u{1f}{n} Zeile\u{1e}",
        );
        assert_eq!(map.get(&("Group", "Grouper", "")), Some(&"Gruppieren"));
        assert_eq!(map.get(&("{n} rows", "", "one")), Some(&"{n} Zeile"));
        assert_eq!(map.len(), 3);
    }

    #[test]
    fn two_meanings_with_the_same_french_have_their_own_words() {
        assert_eq!(Lang::Fr.t("Square", "Carré##power of 2"), "Carré");
        assert_eq!(Lang::En.t("Square", "Carré##power of 2"), "Square");
        let ja = Lang::of_file("ja");
        let (shape, power) = (ja.t("Square", "Carré"), ja.t("Square", "Carré##power of 2"));
        assert!(
            shape != power && ![shape, power].contains(&"Square"),
            "{shape} {power}"
        );
        // a meaning the file does not have shows in English, never the other meaning's word
        assert_eq!(ja.t("Square", "Carré##town square"), "Square");
    }

    #[test]
    fn a_sentence_is_cut_at_its_controls() {
        let en = "Every {n} min";
        assert_eq!(cut_at(en, en, ["{n}"]), (["Every"], " min"));
        // the control comes first in another language
        assert_eq!(cut_at("{n}-minütlich", en, ["{n}"]), ([""], "-minütlich"));
        let two = "{low} to {high}";
        assert_eq!(
            cut_at("von {low} bis {high} an", two, ["{low}", "{high}"]),
            (["von", "bis"], " an")
        );
        // the controls are drawn in the order of the code
        assert_eq!(
            cut_at("{high} ← {low}", two, ["{low}", "{high}"]),
            (["", "to"], "")
        );
    }

    #[test]
    fn the_pseudo_language_is_longer_and_keeps_parameters() {
        let p = Lang::Pseudo.t("Close {name}", "Fermer {name}");
        assert!(
            p.contains("{name}") && p.chars().count() > "Close {name}".len() + 3,
            "{p}"
        );
        assert!(std::ptr::eq(p, Lang::Pseudo.t("Close {name}", "Fermer {name}")));
    }
}
