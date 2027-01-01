//! The reading direction of BIcraft's own visuals (docs/dev/community-visuals.md "Reading
//! direction"): their Style card's `direction` (left to right, right to left, or as the
//! language is written) and the one mirror that turns a finished layout from right to left. Its
//! primitives move to the other side of the visual, texts change the side they are anchored at
//! and are never reversed (`crate::bidi` orders their letters). The layouts themselves know
//! nothing of it.
//!
//! Role: render visual
//!
//! The TypeScript twin is `crates/engine/src/visual_runtime/direction.ts`; the engine's golden
//! tests compare both.

use serde_json::Value;

use crate::spec::{Prim, r2};

/// The values of `style.direction`, the first the default.
pub const DIRECTIONS: [&str; 3] = ["ltr", "rtl", "auto"];

/// The scripts written from right to left a locale tag may name (ISO 15924).
const RTL_SCRIPTS: [&str; 10] = [
    "adlm", "arab", "aran", "hebr", "mand", "nkoo", "rohg", "samr", "syrc", "thaa",
];
/// The languages written from right to left unless their tag names another script.
const RTL_LANGUAGES: [&str; 21] = [
    "ar", "ckb", "dv", "fa", "glk", "he", "iw", "ji", "ks", "lrc", "mzn", "nqo", "pnb", "prs", "ps", "sd",
    "sdh", "syr", "ug", "ur", "yi",
];

/// Whether the language of a BCP 47 tag (`ar-SA`, `uz-Arab-AF`) is written from right to left.
pub fn rtl_locale(locale: &str) -> bool {
    let tag = locale.trim().to_ascii_lowercase();
    let mut parts = tag.split(['-', '_']).take(8);
    let language = parts.next().unwrap_or("");
    let script = parts
        .take_while(|p| p.len() != 1)
        .find(|p| p.len() == 4 && p.bytes().all(|b| b.is_ascii_lowercase()));
    match script {
        Some(s) => RTL_SCRIPTS.contains(&s),
        None => RTL_LANGUAGES.contains(&language),
    }
}

/// Whether a visual whose `style.direction` is `direction` (anything else: the default) is drawn
/// from right to left for a reader of `locale`.
pub fn turned(direction: Option<&str>, locale: &str) -> bool {
    match direction {
        Some("rtl") => true,
        Some("auto") => rtl_locale(locale),
        _ => false,
    }
}

/// Whether snapshot visual `v` is drawn from right to left: by the direction given to it or its page, else
/// by the Style card of one of BIcraft's own, whose `auto` follows `locale` (the snapshot's language).
pub fn drawn_turned(v: &Value, locale: &str) -> bool {
    let direction = [
        "/spec/style/direction",
        "/chart_pack/options/styleDirection",
        "/bicraft_visual/options/style/direction",
    ]
    .iter()
    .find_map(|p| v.pointer(p)?.as_str());
    crate::reads_rtl(v) || turned(direction, locale)
}

/// Sets the `key` of the Style options `style` to right to left: a page or visual given that
/// direction in BIcraft (`page.set_direction`) turns the visual whatever its card says.
pub(crate) fn set(style: &mut Value, key: &str) {
    if !style.is_object() {
        *style = Value::Object(serde_json::Map::new());
    }
    if let Some(o) = style.as_object_mut() {
        o.insert(key.into(), Value::from(DIRECTIONS[1]));
    }
}

/// Primitives `from` to `to` (not included) around the vertical `cx` go to the other side as
/// they are: a dial, read clockwise in every language.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Kept {
    pub from: usize,
    pub to: usize,
    pub cx: f64,
}

/// Turns the primitives of a visual `w` pixels wide, laid out from left to right.
pub(crate) fn mirror(prims: &mut [Prim], w: f64, kept: &[Kept]) {
    let flip = |x: &mut f64| *x = r2(w - *x);
    for (i, p) in prims.iter_mut().enumerate() {
        if let Some(k) = kept.iter().rfind(|k| (k.from..k.to).contains(&i)) {
            p.shift_x(w - 2.0 * k.cx);
            continue;
        }
        match p {
            Prim::Rect { x, w: wide, deco, .. } => {
                *x += *wide;
                flip(x);
                deco.sq = match deco.sq {
                    "l" => "r",
                    "r" => "l",
                    other => other,
                };
                // (a hard shadow stays short of the value, on its new side)
                if let Some(c) = deco.worn.as_mut().and_then(|w| w.cast.as_mut())
                    && c.blur <= 0.0
                {
                    c.x = match deco.sq {
                        "l" => c.x.min(0.0),
                        "r" => c.x.max(0.0),
                        _ => c.x,
                    };
                }
            }
            Prim::Line { x1, x2, .. } => {
                flip(x1);
                flip(x2);
            }
            Prim::Path { points, .. } | Prim::Poly { points, .. } => {
                for (x, _) in points {
                    flip(x);
                }
            }
            Prim::Bands { bands, clip } => {
                let rings = bands.iter_mut().flat_map(|b| b.1.iter_mut()).chain(clip);
                rings.flatten().for_each(|p| flip(&mut p.0));
            }
            Prim::Circle { cx, .. } => flip(cx),
            // (its drawing is not reversed)
            Prim::Icon { x, side, cut, .. } => {
                *x += *side;
                flip(x);
                if let Some((from, _)) = cut {
                    *from = match *from {
                        "l" => "r",
                        "r" => "l",
                        other => other,
                    };
                }
            }
            Prim::Text {
                x, anchor, rotate, ..
            } => {
                flip(x);
                *anchor = match *anchor {
                    "start" => "end",
                    "end" => "start",
                    other => other,
                };
                if *rotate != 0.0 {
                    *rotate = -*rotate;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locale_is_written_as_its_script_or_its_language_says() {
        for tag in ["ar-SA", "he", "fa-IR", "ur-PK", "HE_il", "uz-Arab-AF", "az-Arab"] {
            assert!(rtl_locale(tag), "{tag}");
        }
        for tag in [
            "",
            "en-US",
            "fr-FR",
            "ur-Latn-PK",
            "arn",
            "de-AR",
            "en-x-arab",
            "ja",
        ] {
            assert!(!rtl_locale(tag), "{tag}");
        }
        assert!(turned(Some("auto"), "ar") && !turned(Some("auto"), "en"));
        assert!(turned(Some("rtl"), "en") && !turned(Some("ltr"), "ar"));
        assert!(!turned(None, "ar") && !turned(Some("RTL"), "ar"));
    }
}
