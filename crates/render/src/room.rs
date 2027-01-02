//! How BIcraft's own visuals give way when they are small, the same in our renderer and in the
//! visuals' TypeScript (`crates/engine/src/visual_runtime/room.ts`): first the axis titles, then the
//! legend (beside a low and wide drawing, else left out), then the axis's values and names, every
//! other one, and last the items without room, which are counted (`crate::cuts`).
//! docs/dev/render.md "In a small place" has the order.
//! Role: render visual

use crate::look::{clip_to, width_units};
use crate::side_legend::aside;
use crate::spec::Domain;

/// The least height of a visual that draws axis titles.
const TITLES: f64 = 140.0;
/// Under this height a legend's row takes too much of the drawing: it goes beside one at least
/// `WIDE` wide, and is left out of the others under `LOW`.
const ROWED: f64 = 110.0;
const WIDE: f64 = 300.0;
const LOW: f64 = 96.0;
/// The letters a name on an axis is given before the names are drawn every other one.
const LETTERS: f64 = 7.0;
/// The fewest letters left of a cut name, its ellipsis included: "I…" names nothing.
const FEWEST: usize = 4;

/// The least width of a scale beside its rows' names: under it the values' labels leave it theirs.
pub(crate) const SCALE: f64 = 48.0;

/// Whether a visual `h` high draws its axis titles.
pub(crate) fn titled(h: f64) -> bool {
    h >= TITLES
}

/// Where the legend placed at `place` goes in a `w`×`h` visual: there, at the right, or nowhere ("").
pub(crate) fn legend(place: &'static str, w: f64, h: f64) -> &'static str {
    if aside(place) || h >= ROWED {
        place
    } else if w >= WIDE {
        "Right"
    } else if h < LOW {
        ""
    } else {
        place
    }
}

/// Every how many of `n` labels `step` pixels apart one is drawn, each needing `need` pixels: a
/// number that reaches the last label too when one is near.
pub(crate) fn every(n: usize, step: f64, need: f64) -> usize {
    let least = need / step;
    if n < 2 || least <= 1.0 {
        return 1;
    }
    let last = n - 1;
    if least.is_nan() || least > last as f64 {
        // one label alone
        return n;
    }
    let least = least.ceil() as usize;
    (least..2 * least)
        .find(|e| last.is_multiple_of(*e))
        .unwrap_or(least)
}

/// [`every`] for the ticks of the axis `d` drawn over `room` pixels, their texts `size` high.
pub(crate) fn ticks(d: &Domain, room: f64, size: f64) -> usize {
    every(d.ticks.len(), d.step / (d.hi - d.lo) * room, size + 1.0)
}

/// `s` in `width` pixels, cut with an ellipsis ("" when too little of it is left to name anything).
pub(crate) fn name(s: &str, size: f64, width: f64) -> String {
    let one = size * 0.55;
    if width_units(s) as f64 * one <= width + 0.01 {
        return s.to_string();
    }
    let n = (width / one).floor();
    if n >= FEWEST as f64 && n.is_finite() {
        clip_to(s, n as usize)
    } else {
        String::new()
    }
}

/// The smallest size a name is written at before it is cut.
const LEAST_NAME: f64 = 8.0;

/// The size under `size`, to a tenth, at which `s` is whole in `width` pixels: `size` itself where it is, or where
/// it would be cut at the smallest one too.
pub(crate) fn name_size(s: &str, size: f64, width: f64) -> f64 {
    let units = width_units(s) as f64 * 0.55;
    if units * size <= width + 0.01 {
        return size;
    }
    let less = (width / units * 10.0).floor() / 10.0;
    if less >= LEAST_NAME && less < size {
        less
    } else {
        size
    }
}

/// Most labels placed one by one: past them a drawing has no more.
const MOST: usize = 2000;

/// The room taken in a drawing `w` wide: its upright bars, pixel by pixel, and the labels placed.
pub(crate) struct Taken {
    /// The top and the foot of the bars at each pixel across.
    bars: Vec<(f64, f64)>,
    labels: Vec<[f64; 4]>,
}

impl Taken {
    pub(crate) fn new(w: f64) -> Self {
        let n = w.ceil().clamp(0.0, 20_000.0) as usize;
        Self {
            bars: vec![(f64::INFINITY, f64::NEG_INFINITY); n],
            labels: Vec::new(),
        }
    }

    fn across(&self, a: f64, b: f64) -> std::ops::Range<usize> {
        let at = |x: f64| x.clamp(0.0, self.bars.len() as f64) as usize;
        at(a.floor())..at(b.ceil())
    }

    /// A bar from `x0` to `x1` across and `y0` to `y1` down.
    pub(crate) fn bar(&mut self, x0: f64, x1: f64, y0: f64, y1: f64) {
        let across = self.across(x0, x1);
        for b in self.bars.get_mut(across).into_iter().flatten() {
            *b = (b.0.min(y0), b.1.max(y1));
        }
    }

    /// Places the label at `b` (`[x0, y0, x1, y1]`) unless it would lie over another or, for one
    /// that is not `within` its own mark, over a bar.
    pub(crate) fn place(&mut self, b: [f64; 4], within: bool) -> bool {
        let over =
            |a: &[f64; 4]| a[0] < b[2] + 1.0 && b[0] < a[2] + 1.0 && a[1] + 1.0 < b[3] && b[1] + 1.0 < a[3];
        let bars = self
            .bars
            .get(self.across(b[0] + 1.0, b[2] - 1.0))
            .unwrap_or_default();
        if self.labels.len() >= MOST
            || (!within
                && bars
                    .iter()
                    .any(|(top, foot)| b[3] > top + 1.0 && b[1] < foot - 1.0))
            || self.labels.iter().any(over)
        {
            return false;
        }
        self.labels.push(b);
        true
    }
}

/// The names under an axis's bands of the same width: each in its band, or every other one across
/// several.
pub(crate) struct Names {
    size: f64,
    slot: f64,
    every: usize,
    /// The visual's edges, and the end of the last name drawn.
    lo: f64,
    hi: f64,
    end: f64,
}

impl Names {
    /// Of the names `all` under bands `slot` wide in a visual `w` wide.
    pub(crate) fn new<'a>(all: impl Iterator<Item = &'a str>, size: f64, slot: f64, w: f64) -> Self {
        let (mut n, mut most) = (0, 0);
        for s in all {
            n += 1;
            most = most.max(width_units(s));
        }
        let need = (most as f64).min(LETTERS) * size * 0.55 + 2.0;
        Self {
            size,
            slot,
            every: every(n, slot, need),
            lo: 2.0,
            hi: w - 2.0,
            end: f64::NEG_INFINITY,
        }
    }

    /// Band `i`'s name `s` and its middle, near the band's own, `cx`; `None` when it is left out.
    pub(crate) fn at(&mut self, i: usize, cx: f64, s: &str) -> Option<(f64, String)> {
        if !i.is_multiple_of(self.every) {
            return None;
        }
        let one = self.size * 0.55;
        let room = (self.slot * self.every as f64 - 2.0).min(self.hi - self.lo);
        // (a cut name fills its room: it keeps further from the next)
        let whole = width_units(s) as f64 * one <= room;
        let s = name(s, self.size, if whole { room } else { room - 4.0 });
        let half = width_units(&s) as f64 * one / 2.0;
        let x = cx.min(self.hi - half).max(self.lo + half);
        if s.is_empty() || x - half < self.end + 1.0 {
            return None;
        }
        self.end = x + half;
        Some((x, s))
    }
}
