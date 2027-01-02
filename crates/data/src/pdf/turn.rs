//! Which way a page reads: the glyphs a page shows carry the direction their text runs in; the
//! page is turned so that most of them run left to right, and text that runs another way (a
//! header turned to save room, a stamp across the page) is kept apart, laid out in its own
//! direction (`docs/formats/pdf.md`).
//!
//! Role: convert pdf layout

use std::collections::BTreeMap;

use super::text::Rule;
use super::{layout, reading};

/// A glyph as the page's content places it, in user space (y grows upwards).
#[derive(Debug, Clone)]
pub(crate) struct Shown {
    /// The start of its baseline.
    pub(crate) x: f64,
    pub(crate) y: f64,
    /// The unit vector its text runs along, and how far it goes.
    pub(crate) dir: (f64, f64),
    pub(crate) advance: f64,
    pub(crate) size: f64,
    pub(crate) text: String,
    /// It has the colour of the paper.
    pub(crate) pale: bool,
}

impl Shown {
    /// Its middle, half its height above its baseline.
    pub(crate) fn middle(&self) -> (f64, f64) {
        let (along, up) = (self.advance / 2.0, self.size / 4.0);
        (
            self.x + self.dir.0 * along - self.dir.1 * up,
            self.y + self.dir.1 * along + self.dir.0 * up,
        )
    }
}

/// A glyph of text that runs left to right, y growing upwards.
#[derive(Debug, Clone)]
pub(crate) struct Glyph {
    pub(crate) x0: f64,
    pub(crate) x1: f64,
    pub(crate) y: f64,
    pub(crate) size: f64,
    pub(crate) text: String,
    /// The page is read from right to left: most of its letters are of Arabic, Hebrew or another such script.
    pub(crate) from_right: bool,
}

impl Glyph {
    /// The point that says which cell the glyph is in: the middle of its advance, a little above
    /// its baseline.
    pub(crate) fn middle(&self) -> (f64, f64) {
        ((self.x0 + self.x1) / 2.0, Self::middle_height(self.y, self.size))
    }

    /// Whether it shows nothing.
    pub(crate) fn is_blank(&self) -> bool {
        self.text.chars().all(char::is_whitespace)
    }

    /// The height of that point for a baseline and a font size.
    pub(crate) fn middle_height(y: f64, size: f64) -> f64 {
        y + ABOVE * size
    }
}

/// A glyph of text that runs another way than the page's.
#[derive(Debug, Clone)]
pub(crate) struct Turned {
    /// The direction of its text, in degrees.
    angle: i32,
    /// The glyph in its own direction.
    glyph: Glyph,
    /// Its middle on the page as read.
    pub(crate) middle: (f64, f64),
}

impl Turned {
    /// Whether the text is turned by a right angle, as a cell's may be.
    pub(crate) fn upright_or_side(&self) -> bool {
        self.angle.rem_euclid(90) == 0
    }
}

/// A page turned the way it reads.
#[derive(Debug, Default)]
pub(crate) struct Upright {
    pub(crate) glyphs: Vec<Glyph>,
    pub(crate) turned: Vec<Turned>,
    pub(crate) rules: Vec<Rule>,
}

/// How far above the baseline a glyph's middle is, in font sizes.
const ABOVE: f64 = 0.3;
/// Text whose direction is this close to a right angle (in degrees) runs along it.
const NEAR: f64 = 2.0;

/// The page turned by the right angle most of its characters run along.
pub(crate) fn upright(shown: Vec<Shown>, rules: Vec<Rule>) -> Upright {
    let mut votes = [0usize; 4];
    for s in &shown {
        if let Some(q) = quarter(s.dir)
            && !s.text.chars().all(char::is_whitespace)
            && let Some(v) = votes.get_mut(q)
        {
            *v += 1;
        }
    }
    let most = votes.iter().copied().max().unwrap_or(0);
    let page = votes.iter().position(|v| *v == most).unwrap_or(0);
    let axis = axis_of(page as i32 * 90);
    let from_right = shown.iter().map(|s| reading::leaning(&s.text)).sum::<i64>() > 0;
    let mut out = Upright::default();
    for s in shown {
        let q = quarter(s.dir);
        if q == Some(page) {
            out.glyphs.push(along(s, axis, from_right));
            continue;
        }
        let angle = match q {
            Some(q) => q as i32 * 90,
            None => s.dir.1.atan2(s.dir.0).to_degrees().round() as i32,
        };
        let (dx, dy) = s.dir;
        let half = s.advance / 2.0;
        let middle = (
            s.x + dx * half - dy * ABOVE * s.size,
            s.y + dy * half + dx * ABOVE * s.size,
        );
        out.turned.push(Turned {
            angle,
            middle: turn(middle, axis),
            glyph: along(s, axis_of(angle), from_right),
        });
    }
    out.rules = rules
        .into_iter()
        .map(|r| {
            let (a, b) = (turn((r.x0, r.y0), axis), turn((r.x1, r.y1), axis));
            Rule {
                x0: a.0,
                y0: a.1,
                x1: b.0,
                y1: b.1,
            }
        })
        .collect();
    out
}

/// The lines of turned glyphs, each read in its own direction, those of one direction together.
pub(crate) fn turned_lines<'t>(turned: impl Iterator<Item = &'t Turned>) -> Vec<String> {
    let mut by_angle: BTreeMap<i32, Vec<&Glyph>> = BTreeMap::new();
    for t in turned {
        by_angle.entry(t.angle).or_default().push(&t.glyph);
    }
    by_angle
        .into_values()
        .flat_map(layout::lines)
        .map(|l| {
            let words: Vec<&str> = l.in_order().map(|c| c.text.as_str()).collect();
            words.join(" ")
        })
        .collect()
}

/// The right angle (0 to 3, counterclockwise) a direction runs along.
fn quarter(dir: (f64, f64)) -> Option<usize> {
    let limit = NEAR.to_radians().sin();
    match dir {
        (x, y) if y.abs() <= limit => Some(if x >= 0.0 { 0 } else { 2 }),
        (x, y) if x.abs() <= limit => Some(if y >= 0.0 { 1 } else { 3 }),
        _ => None,
    }
}

/// The unit vector of a direction in degrees, exact for right angles.
fn axis_of(degrees: i32) -> (f64, f64) {
    match degrees.rem_euclid(360) {
        0 => (1.0, 0.0),
        90 => (0.0, 1.0),
        180 => (-1.0, 0.0),
        270 => (0.0, -1.0),
        d => {
            let r = f64::from(d).to_radians();
            (r.cos(), r.sin())
        }
    }
}

/// A point in the frame whose first axis is `axis`.
fn turn((x, y): (f64, f64), (ax, ay): (f64, f64)) -> (f64, f64) {
    (x * ax + y * ay, y * ax - x * ay)
}

/// The glyph in the frame whose first axis is `axis`, along which it runs.
fn along(s: Shown, axis: (f64, f64), from_right: bool) -> Glyph {
    let (x, y) = turn((s.x, s.y), axis);
    Glyph {
        x0: x.min(x + s.advance),
        x1: x.max(x + s.advance),
        y,
        size: s.size,
        text: s.text,
        from_right,
    }
}
