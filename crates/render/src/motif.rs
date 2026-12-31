//! A small motif on a plain colour (docs/formats/visual-identity.md "A small motif on a colour"): the
//! mark keeps its colour, and an icon or a logo of one's own is repeated over it in one ink, by default
//! the one that reads best there, just strong enough to be seen. The choice is a text as that of the icons
//! beside values (`marks`: those of the colours in order, `of`: that of a value, `art`: the drawings in
//! use). It is laid as an image is ([`Pic`]). The TypeScript twin is
//! `crates/engine/src/visual_runtime/motifs.ts`.
//!
//! Role: render visual png

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::identity::{Identity, Mark};
use crate::look::{Look, contrast, mix};
use crate::pictures::{Known, Pic};
use crate::spec::r2;
use crate::value_icons::{MAX_VALUES, is_art, key_of};

/// Most motifs for the colours in order.
pub const MAX_MARKS: usize = 4;
/// The side of a motif and what is left between two, in pixels.
const SIZE: f64 = 14.0;
const GAP: f64 = 14.0;
/// The least side a motif is drawn at, and the narrowest bar that takes one.
const LEAST: f64 = 7.0;
const NARROW: f64 = 10.0;
/// The contrast a motif without a strength of its own has with the colour under it: on a mark, on a ground.
const SEEN: f64 = 1.5;
const FAINT: f64 = 1.14;
/// The contrast a text keeps.
const READ: f64 = 4.5;
/// The motif of a mark in a legend: the part of the swatch it takes.
const SWATCH: f64 = 0.86;
/// The part of a point too small for a mosaic that its one motif takes.
const ALONE: f64 = 0.52;

/// An icon's drawing on the 24-unit grid, or an image of the report.
#[derive(Debug, Clone, PartialEq)]
struct Drawn {
    name: String,
    art: Arc<str>,
    image: Known,
}

/// The motifs of a section (`fills`, `ground`), as its settings give them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Motifs {
    marks: Vec<Drawn>,
    of: HashMap<String, Drawn>,
    size: f64,
    gap: f64,
    turn: f64,
    bricks: bool,
    ink: String,
    color: String,
    strength: Option<f64>,
    seen: f64,
}

/// The shape a motif is laid on: its mark, its box and whether it is a rectangle.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shape {
    pub mark: Mark,
    pub at: [f64; 4],
    pub rect: bool,
    pub circle: bool,
}

impl Motifs {
    /// The motifs `section` of `id` holds; `None` without one that can be drawn.
    pub(crate) fn of(id: &Identity, section: &str) -> Option<Motifs> {
        let list: Value = serde_json::from_str(id.text(section, "motifs")).ok()?;
        let drawn = |v: &Value| -> Option<Drawn> {
            if let Some(name) = v.get("image").and_then(Value::as_str) {
                return Some(Drawn {
                    name: name.to_string(),
                    art: "".into(),
                    image: Known::of(id.get("images", name)?)?,
                });
            }
            let name = v.get("icon")?.as_str()?;
            let art = list.get("art")?.get(name)?.as_str().filter(|d| is_art(d))?;
            Some(Drawn {
                name: name.to_string(),
                art: art.into(),
                image: Known {
                    w: 24.0,
                    h: 24.0,
                    ..Known::default()
                },
            })
        };
        let marks: Vec<Drawn> = list
            .get("marks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_MARKS)
            .filter_map(drawn)
            .collect();
        let of: HashMap<String, Drawn> = list
            .get("of")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .take(MAX_VALUES)
            .filter_map(|(k, v)| Some((key_of(k), drawn(v)?)))
            .collect();
        if marks.is_empty() && of.is_empty() {
            return None;
        }
        Some(Motifs {
            marks,
            of,
            size: id.num(section, "motifSize").unwrap_or(SIZE),
            gap: id.num(section, "motifGap").unwrap_or(GAP),
            turn: id.num(section, "motifTurn").unwrap_or(0.0),
            bricks: id.text(section, "motifRows") != "straight",
            ink: id.text(section, "motifInk").to_string(),
            color: id.text(section, "motifColor").to_string(),
            strength: id.num(section, "motifStrength").map(|n| n / 100.0),
            seen: if section == "ground" { FAINT } else { SEEN },
        })
    }

    /// The first of `names` that has a motif of its own.
    pub(crate) fn value(&self, names: &[String]) -> Option<Arc<str>> {
        let key = names
            .iter()
            .map(|n| key_of(n))
            .find(|k| self.of.contains_key(k))?;
        Some(key.into())
    }

    /// Whether a value has a motif of its own.
    pub(crate) fn by_value(&self) -> bool {
        !self.of.is_empty()
    }

    /// The ink over `fill` and how strong it is.
    fn inked(&self, k: &Look, fill: &str) -> (String, f64) {
        let ink = match self.ink.as_str() {
            "white" => "#FFFFFF".to_string(),
            "dark" => k.dark.to_string(),
            "lighter" => mix(fill, "#FFFFFF", 0.6),
            "darker" => mix(fill, "#000000", 0.6),
            "own" if !self.color.is_empty() => self.color.clone(),
            _ => k.on(fill, fill),
        };
        // as strong on a pale colour as on a deep one
        let even = || {
            (1..20)
                .map(|n| r2(f64::from(n) * 0.05))
                .find(|a| contrast(&mix(fill, &ink, *a), fill) >= self.seen)
                .unwrap_or(1.0)
        };
        let part = self.strength.unwrap_or_else(even);
        (ink, r2(part))
    }

    /// The motif of a mark whose colour is the `n`-th (`value`: that of its value), over `fill`, which is
    /// seen as `under`; `None` for one without a motif, or too small for it.
    pub(crate) fn on(
        &self,
        k: &Look,
        (value, n): (Option<&str>, usize),
        (fill, under): (&str, &str),
        s: Shape,
    ) -> Option<Pic> {
        let of_color = || self.marks.get(n.checked_rem(self.marks.len())?);
        let d = value.and_then(|v| self.of.get(v)).or_else(of_color)?;
        let (ink, opacity) = self.inked(k, under);
        let (iw, ih) = (d.image.w.max(1.0), d.image.h.max(1.0));
        let [x, y, w, h] = s.at;
        let least = w.min(h);
        let mut pic = Pic {
            name: d.name.clone(),
            image: d.image.clone(),
            art: d.art.clone(),
            repeat: "whole".into(),
            ink,
            back: fill.to_string(),
            opacity,
            motif: true,
            ..Pic::default()
        };
        if s.mark == Mark::Swatch {
            // (a few pixels: whole and as strong as it can be)
            (pic.w, pic.h, pic.opacity) = (SWATCH, SWATCH, 1.0);
            return (least >= LEAST).then_some(pic);
        }
        if s.circle && least < self.size * 2.6 {
            (pic.w, pic.h) = (ALONE, ALONE);
            return (least * ALONE >= LEAST).then_some(pic);
        }
        let bar = match s.mark {
            Mark::Bar("b" | "t") => Some(w),
            Mark::Bar("l" | "r") => Some(h),
            _ => None,
        };
        let mut side = self.size;
        match bar {
            // a thin bar has smaller ones, all along it
            Some(across) if across < NARROW => return None,
            Some(across) => side = side.min((across * 0.62).max(LEAST)),
            None if least < side * 1.1 => return None,
            None => {}
        }
        let px = |n: f64| (n * side / iw.max(ih) + 0.5).floor().max(1.0);
        (pic.w, pic.h) = (px(iw), px(ih));
        (pic.gap, pic.gap_y) = (self.gap, self.gap);
        pic.turn = self.turn;
        let mut few = false;
        // the motifs are whole from side to side: the space between them gives way
        let mut fitted = |long: f64, of: f64| {
            let n = (long / (of + self.gap)).round().max(1.0);
            few |= n < 3.0;
            (long / n - of).max(0.0)
        };
        if s.rect && self.turn == 0.0 {
            match s.mark {
                Mark::Bar("b" | "t") => pic.gap = r2(fitted(w, pic.w)),
                Mark::Bar("l" | "r") => pic.gap_y = r2(fitted(h, pic.h)),
                Mark::None => {}
                _ => (pic.gap, pic.gap_y) = (r2(fitted(w, pic.w)), r2(fitted(h, pic.h))),
            }
        }
        pic.repeat = if self.bricks && !few { "bricks" } else { "side" }.into();
        if s.mark == Mark::Bar("t") || s.mark == Mark::Bar("l") {
            // from the baseline, as those that grow the other way
            pic.from = Some([x, y, w, h].map(r2));
        }
        Some(pic)
    }

    /// The motif laid over a ground from `a` to `b`, in the box `at`.
    pub(crate) fn ground(&self, k: &Look, a: &str, b: &str, at: [f64; 4]) -> Option<Pic> {
        let mid = mix(a, b, 0.5);
        let s = Shape {
            mark: Mark::None,
            at,
            rect: true,
            circle: false,
        };
        let mut pic = self.on(k, (None, 0), ("", &mid), s)?;
        pic.from = Some(at.map(r2));
        Some(pic)
    }

    /// The plate a text in `ink` needs over the ground from `a` to `b` this is laid on: the ground's colour
    /// where the ink would not read on the motif. None else: a motif cut round every name is seen more than
    /// one that goes on faintly under it.
    pub(crate) fn plate(&self, k: &Look, ink: &str, (a, b): (&str, &str)) -> Option<String> {
        let (over, part) = self.inked(k, &mix(a, b, 0.5));
        let reads = [a, b]
            .iter()
            .all(|g| contrast(ink, g).min(contrast(ink, &mix(g, &over, part))) >= READ);
        (!reads).then(|| a.to_string())
    }
}

/// The picture of a box `w` by `h` with a small motif repeated over it, for a page's background or a sample: the
/// icon whose drawing is `art`, or the image file `bytes`, as `settings` lay it (`size`, `gap`, `rows`, `turn`,
/// `ink`, `color`, `strength`, as `motifSize`… of `section`) over the colour `paper`, which is not in the picture.
pub fn picture(
    section: &str,
    art: &str,
    bytes: Option<&[u8]>,
    settings: &Value,
    paper: &str,
    (w, h): (f64, f64),
) -> Result<Vec<u8>, String> {
    let img = bytes.map(|b| crate::pictures::pixels(b, 512)).transpose()?;
    let known = match &img {
        Some(i) => {
            json!({"w": i.width(), "h": i.height(), "opaque": i.pixels().iter().all(|p| p.alpha() == 255)})
        }
        None => Value::Null,
    };
    let list = match &img {
        Some(_) => json!({"marks": [{"image": "page"}]}),
        None => json!({"marks": [{"icon": "page"}], "art": {"page": art}}),
    };
    let mut set = json!({"motifs": list.to_string()});
    for (key, x) in settings.as_object().into_iter().flatten() {
        set[setting_of(key)] = x.clone();
    }
    let id = Identity::of(Some(&json!({section: set, "images": {"page": known}})))
        .ok_or("internal: no setting of a motif")?;
    let k = Look::of(None, Some(&json!({"background": paper})));
    let pic = Motifs::of(&id, section)
        .and_then(|m| m.ground(&k, paper, paper, [0.0, 0.0, w, h]))
        .ok_or("there is no room for this motif, or it has no drawing")?;
    crate::pictures::page_of(&pic, img.as_ref(), w, h)
}

/// The key of the setting `name` of a motif, as an identity has it (`size`: `motifSize`).
pub fn setting_of(name: &str) -> String {
    let mut c = name.chars();
    let first = c.next().map(|c| c.to_ascii_uppercase()).unwrap_or_default();
    format!("motif{first}{}", c.as_str())
}

/// The motifs of the ground of look `k`; none where an image is its ground.
pub(crate) fn of_ground(k: &Look) -> Option<Motifs> {
    let id = k.id.as_deref().filter(|id| !id.pictured())?;
    Motifs::of(id, "ground")
}

/// The colours of the ground of look `k`, from one end to the other.
pub(crate) fn ground_of(k: &Look) -> (String, String) {
    let set = |key: &str| {
        k.id.as_ref()
            .map(|id| id.text("ground", key))
            .filter(|c| !c.is_empty())
    };
    let a = set("color").unwrap_or(&k.back).to_string();
    let b = set("color").and_then(|_| set("to")).unwrap_or(&a).to_string();
    (a, b)
}

#[cfg(test)]
#[path = "motif_tests.rs"]
mod tests;
