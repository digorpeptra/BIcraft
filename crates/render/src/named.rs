//! The colours an author gives by name to the series, groups or categories of one of BIcraft's visuals
//! (`fills.named`, docs/formats/visual-identity.md "A colour for each name"): `North = #D9820B; South = #117568`.
//! A name keeps its colour whatever the filter, the order or the page, where a colour by place goes to another value.
//! The TypeScript twin is `crates/engine/src/visual_runtime/named.ts`.
//!
//! Role: find visual colour

use std::collections::HashMap;

use crate::look::Look;
use crate::value_icons::{bare, key_of};

/// Most names read of one text.
const MAX_NAMES: usize = 1000;

/// The names and colours (`#RRGGBB`) of `text`, in order. A name may hold `=`, `;` and `#`: it ends at the last `=`
/// that a colour follows, and the pair at the `;` or the end of the text after that colour.
pub fn pairs(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let (mut rest, mut from) = (text, 0);
    while let Some(i) = rest.get(from..).and_then(|r| r.find('=')) {
        let at = from.saturating_add(i);
        let after = rest.get(at.saturating_add(1)..).unwrap_or_default().trim_start();
        let color = after.get(..7).filter(|c| crate::bvis::is_color(c));
        let end = color.and_then(|_| {
            let tail = after.get(7..)?.trim_start();
            if tail.is_empty() {
                Some(tail)
            } else {
                tail.strip_prefix(';')
            }
        });
        let (Some(color), Some(tail)) = (color, end) else {
            from = at.saturating_add(1);
            continue;
        };
        let name = rest.get(..at).unwrap_or_default().trim();
        if !name.is_empty() {
            out.push((name.to_string(), color.to_ascii_uppercase()));
        }
        if out.len() >= MAX_NAMES {
            break;
        }
        (rest, from) = (tail, 0);
    }
    out
}

/// The text [`pairs`] reads back.
pub fn text_of(pairs: &[(String, String)]) -> String {
    let each: Vec<String> = pairs.iter().map(|(n, c)| format!("{n} = {c}")).collect();
    each.join("; ")
}

/// The key of a name: as an icon's ([`key_of`]), a whole number without the marks between its thousands, so that a year has the
/// colour it was given when it was still written `2,017`.
fn named_key(name: &str) -> String {
    let key = key_of(name);
    let mut parts = key.split([',', '.', ' ', '\u{a0}', '\u{202f}', '\u{2019}', '\'']);
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    let first = parts.next().is_some_and(|p| p.len() <= 3 && digits(p));
    if first && parts.all(|p| p.len() == 3 && digits(p)) {
        key.chars().filter(char::is_ascii_digit).collect()
    } else {
        key
    }
}

/// The colours by name a look carries.
#[derive(Debug, Default)]
pub(crate) struct Named(HashMap<String, String>);

impl Named {
    pub(crate) fn of(k: &Look) -> Named {
        let text = k.id.as_ref().map_or("", |id| id.text("fills", "named"));
        let mut out = HashMap::new();
        for (name, color) in pairs(text) {
            out.entry(named_key(&name)).or_insert(color);
        }
        Named(out)
    }

    /// The colour of the value drawn as `label`, `other` without one of its own.
    pub(crate) fn ink(&self, label: &str, other: String) -> String {
        if self.0.is_empty() {
            return other;
        }
        let key = named_key(&bare(label));
        self.0.get(&key).cloned().unwrap_or(other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_may_hold_what_parts_the_pairs() {
        let of = |t: &str| pairs(t);
        let pair = |n: &str, c: &str| (n.to_string(), c.to_string());
        assert_eq!(
            of(" North = #d9820b;South=#117568 ; "),
            [pair("North", "#D9820B"), pair("South", "#117568")]
        );
        let odd = [
            pair("a = b; c", "#112233"),
            pair("#1; x", "#445566"),
            pair("é = #12", "#778899"),
        ];
        assert_eq!(of(&text_of(&odd)), odd);
        for nothing in [
            "",
            "North",
            "= #112233",
            "North = red",
            "North = #12345",
            "North = #1122334",
        ] {
            assert!(of(nothing).is_empty(), "{nothing}");
        }
    }
}
