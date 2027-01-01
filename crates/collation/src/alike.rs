//! Which texts may be one value of a language, told by their letters without a key made of any: two texts that
//! [`Collation::equivalent`] takes for one have the same hash here. Of letters a language takes for one, most differ by
//! their case alone.
//! Role: match text (locale)

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::linguistic::{Collation, T_OTHER_DIGIT};
use crate::tailoring::Tailoring;

/// The first characters, told by themselves alone: Latin with its accents, the letters that languages move.
const KEPT: usize = 0x250;

/// Characters a page of the others has.
const PAGE: usize = 256;

/// Characters from which none is told: private ones.
const END: usize = 0x4_0000;

/// In what a character stands for: some that stand for the same differ by more than their case (`ş` and `ș`, `ς` and `σ`).
const MIXED: u32 = 1 << 31;

/// What each character of a language stands for: the same number for those that weigh the same, whatever stands beside
/// them; 0: a character whose neighbours count, or that some other text writes otherwise.
struct Letters {
    collation: Collation,
    first: [u32; KEPT],
    /// The others, made as they are met.
    pages: Vec<OnceLock<[u32; PAGE]>>,
    /// Whether `i` and `I` are two letters, each with a capital or a small one of its own.
    dotted: bool,
}

impl Letters {
    /// Those of the language of `tailoring`.
    fn of(tailoring: Tailoring) -> Option<&'static Letters> {
        static EACH: [OnceLock<Letters>; Tailoring::Thai as usize + 1] =
            [const { OnceLock::new() }; Tailoring::Thai as usize + 1];
        let of = || {
            // (accents compared from the end of a text change which is first, not which are one)
            let collation = Collation::Linguistic {
                french_accents: false,
                tailoring,
            };
            let mut first = std::array::from_fn(|c| weighed(&collation, c, true));
            note_mixed(0, &mut first);
            Letters {
                collation,
                first,
                pages: (KEPT / PAGE..END / PAGE).map(|_| OnceLock::new()).collect(),
                dotted: tailoring == Tailoring::Turkish,
            }
        };
        Some(EACH.get(tailoring as usize)?.get_or_init(of))
    }

    #[inline]
    fn get(&self, c: char) -> u32 {
        let c = u32::from(c) as usize;
        if let Some(own) = self.first.get(c) {
            return *own;
        }
        let page = (c / PAGE)
            .checked_sub(KEPT / PAGE)
            .and_then(|p| self.pages.get(p));
        let Some(page) = page else { return 0 };
        let from = c / PAGE * PAGE;
        let made = page.get_or_init(|| {
            let mut made = std::array::from_fn(|i| self.other(from.saturating_add(i)));
            note_mixed(from, &mut made);
            made
        });
        made.get(c % PAGE).copied().unwrap_or(0)
    }

    /// What the character `c`, not one of the first, stands for.
    fn other(&self, c: usize) -> u32 {
        match weighed(&self.collation, c, false) {
            // (the sign of the kelvin is a `K`: a text of ASCII letters alone would not know)
            own if self.first.iter().any(|first| first & !MIXED == own) => 0,
            own => own,
        }
    }

    /// Whether the case of its letters alone tells `s` from another text of printable ASCII characters, and no other text is it.
    #[inline]
    fn is_plain(&self, s: &[u8]) -> bool {
        is_all_printable(s) && !(self.dotted && s.iter().any(|b| matches!(b, b'i' | b'I')))
    }
}

/// What the character `c` weighs by itself, as a number that is never 0; 0: it adds to what stands before it, weighs nothing or, unless
/// `several`, is written as several letters.
fn weighed(collation: &Collation, c: usize, several: bool) -> u32 {
    let Some(c) = u32::try_from(c).ok().and_then(char::from_u32) else {
        return 0;
    };
    // (Thai vowels stand before the consonant they are read after, and its marks follow it)
    let thai = matches!(
        collation,
        Collation::Linguistic {
            tailoring: Tailoring::Thai,
            ..
        }
    );
    if thai && ('\u{E00}'..='\u{E7F}').contains(&c) {
        return 0;
    }
    let key = collation.sort_key(c.encode_utf8(&mut [0; 4]));
    let alone = key.primary.len() == 1 || several && key.primary.len() > 1;
    // (a mark by itself has an accent and no letter)
    if !alone && !(key.secondary.is_empty() && key.special.len() == 1) {
        return 0;
    }
    let mut h = 0u64;
    for w in &key.primary {
        h = mixed(h, *w);
    }
    let marks = key.secondary.iter().zip(&key.tertiary);
    for (s, t) in marks {
        h = mixed(h, u64::from(*s) << 8 | u64::from(*t));
    }
    for (_, w) in &key.special {
        h = mixed(h, 1 << 40 | u64::from(*w));
    }
    // (a digit of several writings is one: they are on other pages)
    let mixed = if key.tertiary.contains(&T_OTHER_DIGIT) {
        MIXED
    } else {
        0
    };
    ((h >> 33) as u32).max(1) | mixed
}

/// Marks those of `each`, what the characters from `from` on stand for, that stand for the same as another one whose small letter is not
/// theirs.
fn note_mixed(from: usize, each: &mut [u32]) {
    let small = |i: usize| {
        let c = char::from_u32(u32::try_from(from.saturating_add(i)).ok()?)?;
        let mut small = c.to_lowercase();
        Some(match (small.next(), small.next()) {
            (Some(one), None) => one,
            _ => c,
        })
    };
    let mut met: HashMap<u32, (Option<char>, bool)> = HashMap::new();
    for (i, own) in each.iter().enumerate() {
        let of = met.entry(*own).or_insert((small(i), false));
        of.1 |= of.0 != small(i);
    }
    for own in each.iter_mut().filter(|own| **own != 0) {
        if met.get(own).is_some_and(|(_, mixed)| *mixed) {
            *own |= MIXED;
        }
    }
}

#[inline]
fn mixed(h: u64, w: u64) -> u64 {
    let h = (h ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    h ^ (h >> 32)
}

/// Eight ASCII bytes with their capital letters small.
#[inline]
fn lowered(w: u64) -> u64 {
    const LOW: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x80 * LOW;
    let from_a = w.wrapping_add((0x80 - 0x41) * LOW);
    let past_z = w.wrapping_add((0x80 - 0x5b) * LOW);
    w | ((from_a & !past_z & HIGH) >> 2)
}

/// Whether each of eight bytes is a printable ASCII character.
#[inline]
fn is_printable(w: u64) -> bool {
    const LOW: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x80 * LOW;
    // (a byte under the space, or past the tilde, has its high bit after one of these)
    let under = (w | HIGH).wrapping_sub(0x20 * LOW);
    let past = (w & !HIGH).wrapping_add(LOW);
    (w | !under | past) & HIGH == 0
}

/// Whether each byte of `s` is a printable ASCII character.
#[inline]
fn is_all_printable(s: &[u8]) -> bool {
    let (words, rest) = s.as_chunks::<8>();
    words.iter().all(|w| is_printable(u64::from_le_bytes(*w)))
        && rest.iter().all(|b| (b' '..=b'~').contains(b))
}

impl Collation {
    fn letters(&self) -> Option<&'static Letters> {
        match self {
            Collation::Linguistic { tailoring, .. } => Letters::of(*tailoring),
            Collation::Ordinal => None,
        }
    }

    /// A hash that two texts have alike when [`Collation::equivalent`] takes them for one (others may too). `None`: the
    /// letters of `s` do not tell, its key does; a text that has a hash is then no other's that has none only when
    /// both keys are made.
    pub fn letters_hash(&self, s: &str) -> Option<u64> {
        let letters = self.letters()?;
        let (words, rest) = s.as_bytes().as_chunks::<8>();
        let mut last = [b' '; 8];
        for (slot, b) in last.iter_mut().zip(rest) {
            *slot = *b;
        }
        let (mut h, mut plain) = (s.len() as u64, true);
        for w in words.iter().chain([&last]) {
            let w = u64::from_le_bytes(*w);
            plain &= is_printable(w);
            h = mixed(h, lowered(w));
        }
        if plain && (!letters.dotted || letters.is_plain(s.as_bytes())) {
            return Some(h);
        }
        let mut h = 0u64;
        for c in s.chars() {
            let c = Some(letters.get(c)).filter(|c| *c != 0)?;
            h = mixed(h, u64::from(c));
        }
        Some(h)
    }

    /// What tells whether texts that are one all hold the letters `sought`, whatever their case, or none does.
    pub fn spellings(&self, sought: &[char]) -> Option<Spellings> {
        let letters = self.letters()?;
        let mixed = sought.iter().any(|c| matches!(letters.get(*c), 0 | MIXED..));
        Some(Spellings { letters, mixed })
    }

    /// `text`, to be looked for among others; `None`: texts are told apart by their code units.
    pub fn alike<'t>(&self, text: &'t str) -> Option<Alike<'t>> {
        let letters = self.letters()?;
        let each: Vec<u32> = text.chars().map(|c| letters.get(c)).collect();
        Some(Alike {
            text,
            collation: *self,
            letters,
            plain: letters.is_plain(text.as_bytes()),
            each: Some(each).filter(|each| !each.contains(&0)),
        })
    }
}

/// A text looked for among others as a language tells them apart ([`Collation::equivalent`]): most are told by their first letters, and
/// a key is made of few.
#[derive(Clone)]
pub struct Alike<'t> {
    text: &'t str,
    collation: Collation,
    letters: &'static Letters,
    /// See [`Letters::is_plain`].
    plain: bool,
    /// What its characters stand for; `None`: some do not tell.
    each: Option<Vec<u32>>,
}

impl std::fmt::Debug for Alike<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Alike").field(&self.text).finish()
    }
}

impl Alike<'_> {
    /// Whether the language takes the text whose bytes are `other` for it.
    #[inline]
    pub fn is(&self, other: &[u8]) -> bool {
        if self.plain && is_all_printable(other) {
            return other.eq_ignore_ascii_case(self.text.as_bytes());
        }
        std::str::from_utf8(other)
            .is_ok_and(|other| self.may_be(other, true) && self.collation.equivalent(self.text, other))
    }

    /// Whether its first letters tell it from others.
    pub fn is_told(&self) -> bool {
        self.each.as_ref().is_some_and(|each| !each.is_empty())
    }

    /// `false`: it is no text that starts with `start`.
    pub fn may_start(&self, start: &str) -> bool {
        self.may_be(start, false)
    }

    /// `false`: it is not `other`, or, unless that is `whole`, no text that starts so.
    fn may_be(&self, other: &str, whole: bool) -> bool {
        let Some(each) = &self.each else { return true };
        let mut own = each.iter();
        let mut chars = other.chars();
        while let Some(c) = chars.next() {
            let c = self.letters.get(c);
            if c == 0 {
                return true;
            }
            if own.next() != Some(&c) {
                // (a mark that follows a letter changes it)
                let next = chars.next().map(|next| self.letters.get(next));
                return next.map_or(!whole, |next| next == 0);
            }
        }
        !whole || own.next().is_none()
    }
}

/// See [`Collation::spellings`].
#[derive(Clone, Copy)]
pub struct Spellings {
    letters: &'static Letters,
    /// Some of the letters sought are not those of every text that is one with a text that has them.
    mixed: bool,
}

impl Spellings {
    /// Whether every text that is one with some of `texts`, written one after the other, holds what is sought when it does. `false`:
    /// not known. All the texts of a column are to be asked.
    pub fn agree(&self, texts: &[u8]) -> bool {
        if is_all_printable(texts) {
            return true;
        }
        let told = |texts: &str| texts.chars().all(|c| self.letters.get(c) != 0);
        !self.mixed && std::str::from_utf8(texts).is_ok_and(told)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The nine languages of the interface's readers and those whose letters stand elsewhere.
    const CULTURES: &[&str] = &[
        "en-GB",
        "fr-FR",
        "fr-CA",
        "de-DE",
        "es-ES",
        "it-IT",
        "pt-BR",
        "ja-JP",
        "ar-SA",
        "sv-SE",
        "da-DK",
        "nb-NO",
        "pl-PL",
        "cs-CZ",
        "sk-SK",
        "tr-TR",
        "ro-RO",
        "hu-HU",
        "lt-LT",
        "lv-LV",
        "et-EE",
        "hr-HR",
        "sl-SI",
        "is-IS",
        "kk-KZ",
        "sr-Cyrl-RS",
        "th-TH",
    ];

    fn check(c: &Collation, texts: &[String], bad: &mut Vec<String>) -> usize {
        let mut by_key: HashMap<_, Vec<&String>> = HashMap::new();
        for t in texts {
            by_key.entry(c.equivalence_key(t)).or_default().push(t);
        }
        let mut alike = 0;
        for same in by_key.values() {
            let first = c.letters_hash(same[0]);
            for t in &same[1..] {
                alike += usize::from(*t != same[0]);
                // (one without a hash makes every text's key the judge)
                if let (Some(a), Some(b)) = (first, c.letters_hash(t))
                    && a != b
                {
                    bad.push(format!("{:?} {t:?}", same[0]));
                }
            }
        }
        alike
    }

    #[test]
    fn texts_that_are_one_have_one_hash() {
        let mut x = 7u64;
        let mut next = |n: usize| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as usize % n
        };
        let all: Vec<char> = (0..0x250u32)
            .chain(0x2010..0x2020)
            .chain(0xFF01..0xFF5F)
            .filter_map(char::from_u32)
            .collect();
        for culture in CULTURES {
            let c = Collation::for_culture(culture);
            let mut bad = Vec::new();
            // each character, then each two of the letters that rules name
            let one: Vec<String> = all.iter().map(char::to_string).collect();
            check(&c, &one, &mut bad);
            let some = [
                "a", "A", "e", "E", "æ", "Æ", "å", "c", "s", "z", "h", "d", "ž", "ǆ", "Dž", "l", "j", "ǉ",
                "n", "ß", "œ", "o", "i", "I", "ı", "-", "'", " ", "\u{301}", "é",
            ];
            let mut alike = 0;
            for _ in 0..40 {
                let few: Vec<&str> = (0..4).map(|_| some[next(some.len())]).collect();
                let mut texts: Vec<String> = Vec::new();
                for n in 0..4usize.pow(5) {
                    let mut n = n;
                    let mut t = String::new();
                    while n > 0 {
                        t.push_str(few[n % 4]);
                        n /= 4;
                    }
                    texts.push(t.to_uppercase());
                    texts.push(t);
                }
                texts.sort();
                texts.dedup();
                alike += check(&c, &texts, &mut bad);
            }
            assert!(
                bad.is_empty(),
                "{culture}: {} {:?}",
                bad.len(),
                &bad[..bad.len().min(12)]
            );
            assert!(alike > 100, "{culture}: {alike}");
        }
    }

    /// Every character by itself, in each language: those that are one have one hash, and few are left without.
    #[test]
    fn characters_that_are_one_have_one_hash() {
        for culture in CULTURES {
            let c = Collation::for_culture(culture);
            let mut by_key: HashMap<_, (char, Option<u64>)> = HashMap::new();
            let (mut told, mut asked) = (0, 0);
            // (all of them once, then those of alphabets, which some languages move)
            let last = if *culture == "fr-FR" { 0x3_0000 } else { 0x600 };
            for ch in (0..last).filter_map(char::from_u32) {
                let s = ch.to_string();
                let own = c.letters_hash(&s);
                asked += 1;
                told += usize::from(own.is_some());
                let (first, had) = *by_key.entry(c.equivalence_key(&s)).or_insert((ch, own));
                if let (Some(a), Some(b)) = (own, had) {
                    assert_eq!(a, b, "{culture}: {first:?} {ch:?}");
                    assert_eq!(first.len_utf16(), ch.len_utf16(), "{culture}: {first:?} {ch:?}");
                }
            }
            assert!(told > asked / 2, "{culture}: {told} of {asked}");
        }
    }

    /// Texts of several writings: a text looked for is the one its key is that of, and no text that starts otherwise.
    #[test]
    fn a_text_looked_for_is_the_one_of_its_key() {
        let some: Vec<char> = "aAhHcCiIıİşŞșëėéÉsSzZkK\u{212A}ßẞæǆžŽd12-' \t\u{1}\u{AD}\u{301}\u{308}ｋＫカｶかガ㌔漢字語한글ΣςσёЁеЕіІїกเ่บ😀😁⑩①⓪…"
            .chars()
            .collect();
        let mut x = 11u64;
        let mut next = |n: usize| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as usize % n
        };
        let (mut same, mut told) = (0, 0);
        for culture in CULTURES {
            let c = Collation::for_culture(culture);
            for _ in 0..150 {
                let few: Vec<char> = (0..4).map(|_| some[next(some.len())]).collect();
                let texts: Vec<String> = (0..40)
                    .map(|_| {
                        let text: String = (0..next(5)).map(|_| few[next(few.len())]).collect();
                        match next(3) {
                            0 => text.to_uppercase(),
                            1 => text.to_lowercase(),
                            _ => text,
                        }
                    })
                    .collect();
                for text in &texts {
                    let alike = c.alike(text).unwrap();
                    for other in &texts {
                        let want = c.equivalent(text, other);
                        assert_eq!(alike.is(other.as_bytes()), want, "{culture}: {text:?} {other:?}");
                        same += usize::from(want && text != other);
                        let start: String = other.chars().take(2).collect();
                        assert!(!want || alike.may_start(&start), "{culture}: {text:?} {other:?}");
                        told += usize::from(!alike.may_start(&start));
                    }
                }
            }
        }
        assert!(same > 10_000 && told > 100_000, "{same} {told}");
    }
}
