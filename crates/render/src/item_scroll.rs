//! The scroll of the items that have no room in the bullet, the dumbbell, the box plot and the
//! gauge's small multiples: which are in view, the bar beside them, and what the line under the
//! drawing says of the others. The layouts keep one scale over every item, in view or not. The
//! TypeScript twin is `crates/engine/src/visual_runtime/scroll.ts`.
//! Role: navigate visual

use std::ops::Range;

use serde_json::Value;

use crate::chart_pack::table::{BAR, Scroll, thumb, whole};
use crate::cuts::{Cuts, MAX_ROWS};
use crate::data::Ctx;
use crate::look::Look;
use crate::spec::Prim;

/// What a bar down takes from the width: it stands in the visual's own margin for the rest.
pub(crate) const SIDE: f64 = 4.0;

/// Where the reader scrolled the items to, and whether a reader can: a file, an export and a
/// picture drawn once have no bar, they count what is left out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Reader {
    first: usize,
    moves: bool,
}

impl Reader {
    /// From a layout's options: `$first` the first item asked for (no scroll without it), `$still`
    /// for a drawing no one scrolls.
    pub(crate) fn of(o: &Value) -> Self {
        let first = o.get("$first").filter(|v| v.is_number());
        Self {
            first: whole(first, MAX_ROWS, 0),
            moves: first.is_some() && o.get("$still").and_then(Value::as_bool) != Some(true),
        }
    }

    /// Adds the reader's place to a layout's options `o`.
    pub(crate) fn add(o: &mut Value, ctx: &Ctx<'_>) {
        if let Some(o) = o.as_object_mut() {
            o.insert("$first".into(), ctx.scrolled_to().into());
            let still = !ctx.ix.on() || ctx.still || ctx.ix.in_panel();
            o.insert("$still".into(), still.into());
        }
    }
}

/// The items of a drawing in view: `shown` places of `count` items from item `first`, which moves
/// by `per` (a row of small multiples).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct View {
    pub first: usize,
    pub shown: usize,
    pub count: usize,
    pub per: usize,
    /// The reader has a bar to move them.
    pub bar: bool,
}

impl View {
    pub(crate) fn new(r: Reader, count: usize, shown: usize, per: usize) -> Self {
        let (shown, per) = (shown.max(1), per.max(1));
        let last = count.saturating_sub(shown).div_ceil(per) * per;
        Self {
            first: r.first.min(last) / per * per,
            shown,
            count,
            per,
            bar: r.moves && count > shown,
        }
    }

    pub(crate) fn range(&self) -> Range<usize> {
        self.first..self.first.saturating_add(self.shown).min(self.count)
    }

    /// Counts the items out of view in the words of phrase `left`; for a reader who scrolls, says
    /// which are in view, in those of `seen`.
    pub(crate) fn count_in(&self, cuts: &mut Cuts, left: &'static str, seen: &'static str) {
        let r = self.range();
        if self.bar {
            cuts.seen(seen, r.start + 1, r.end, self.count);
        } else {
            cuts.add(left, self.count.saturating_sub(r.len()));
        }
    }

    /// Draws the bar at the right of the items between `top` and `foot` of a drawing `w` wide, an
    /// item (a row of them) `step` high; the wheel scrolls over `area`.
    pub(crate) fn down(
        &self,
        out: &mut Vec<Prim>,
        k: &Look,
        unit: &'static str,
        step: f64,
        [w, top, foot]: [f64; 3],
        area: [f64; 4],
    ) -> Option<Scroll> {
        self.strip(out, k, (unit, false, step), [w - BAR, top, BAR, foot - top], area)
    }

    /// Draws the bar under the items between `left` and `right`, in the margin at the foot of a
    /// drawing `h` high.
    pub(crate) fn across(
        &self,
        out: &mut Vec<Prim>,
        k: &Look,
        unit: &'static str,
        step: f64,
        [left, right, h]: [f64; 3],
        area: [f64; 4],
    ) -> Option<Scroll> {
        self.strip(
            out,
            k,
            (unit, true, step),
            [left, h - BAR, right - left, BAR],
            area,
        )
    }

    fn strip(
        &self,
        out: &mut Vec<Prim>,
        k: &Look,
        (unit, across, step): (&'static str, bool, f64),
        bar: [f64; 4],
        area: [f64; 4],
    ) -> Option<Scroll> {
        if !self.bar {
            return None;
        }
        let (p, s) = thumb(
            k,
            Scroll {
                unit,
                across,
                first: self.first,
                shown: self.shown,
                count: self.count,
                per: self.per,
                step,
                area,
                bar,
                thumb: [0.0; 2],
                start: 0,
                reversed: false,
            },
        );
        out.push(p);
        Some(s)
    }
}
