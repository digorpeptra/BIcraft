//! Which texts may be one value of a language, told by their letters without a key made of any: two texts that
//! [`Collation::equivalent`] takes for one have the same hash here. Of letters a language takes for one, most differ by
//! their case alone.
//! Role: match text (locale)

use crate::linguistic::Collation;
use crate::tailoring::Tailoring;

/// The first characters, whose small letters are kept: Latin with its accents.
const KEPT: usize = 0x250;

/// Letters that some language takes for another one than their capital or small one: Romanian `ş` for `ș`, Czech `ė` for `ë`,
/// Polish `ŋ` for `ń`.
const OTHERWISE: &str = "ŊŋĖėȦȧİıŞşȘșŢţȚț";

/// What stands for each of the first characters, the same for those that are one but for their case; 0: a character
/// whose neighbours count, or that some other text writes otherwise.
fn small_letters() -> &'static [u16; KEPT] {
    static SMALL: std::sync::OnceLock<[u16; KEPT]> = std::sync::OnceLock::new();
    SMALL.get_or_init(|| {
        std::array::from_fn(|c| {
            let c = u32::try_from(c).ok().and_then(char::from_u32).unwrap_or('\0');
            // (controls and the soft hyphen weigh nothing: where they stand is not in the key)
            if c.is_control() || c == '\u{AD}' || OTHERWISE.contains(c) {
                return 0;
            }
            let mut small = c.to_lowercase();
            let small = match (small.next(), small.next()) {
                (Some(one), None) => one,
                _ => c,
            };
            u16::try_from(u32::from(small)).unwrap_or(0)
        })
    })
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

impl Collation {
    /// A hash that two texts have alike when [`Collation::equivalent`] takes them for one (others may too). `None`: the
    /// letters of `s` do not tell, its key does; a text that has a hash is then no other's that has none only when
    /// both keys are made.
    pub fn letters_hash(&self, s: &str) -> Option<u64> {
        let Collation::Linguistic { tailoring, .. } = self else {
            return None;
        };
        // (its `I` is the capital of `ı`, and `İ` that of `i`)
        if *tailoring == Tailoring::Turkish {
            return None;
        }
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
        if plain {
            return Some(h);
        }
        let small = small_letters();
        let mut h = 0u64;
        for c in s.chars() {
            let c = small.get(u32::from(c) as usize).copied().filter(|c| *c != 0)?;
            h = mixed(h, u64::from(c));
        }
        Some(h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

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
}
