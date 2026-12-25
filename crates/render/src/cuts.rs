//! What one of BIcraft's own visuals does not draw past its limits, counted by its layout and said
//! in one line under it, in the words the built-in charts use ("First rows only: 1,000 / 5,000",
//! "Negative values not drawn: 3"). The line is drawn alike by the visual in Power BI
//! (`crates/engine/src/visual_runtime/cuts.ts`, the TypeScript twin); the same words in English are
//! the visual's note in `report.render`'s answer. A visual with nothing to draw says why in its
//! middle ("No values to draw."). Every limit is in docs/drawing-limits.md.
//! Role: format visual warning

use serde_json::{Value, json};

use crate::chart_pack::fit;
use crate::data::Dataset;
use crate::look::{Look, clip_to, width_units};
use crate::spec::{Prim, fmt_fixed, local_num, r2, text};
use crate::visual_words::{fill, word};

/// Most rows one of BIcraft's visuals reads: the most Power BI gives a visual in one data view.
pub const MAX_ROWS: usize = 30_000;
/// The height the line takes from the drawing.
pub const ROW: f64 = 14.0;
/// The least height of a visual that has room for the line and a drawing over it.
const LEAST: f64 = 72.0;
/// From the visual's edges to the line.
const PAD: f64 = 8.0;

const FIRST_ROWS: &str = "First rows only: {0}";
const NO_VALUE: &str = "No values to draw.";
const NONE_ABOVE: &str = "No value above zero to draw.";
const NO_ROOM: &str = "Not enough room to draw.";

/// One thing left out.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cut {
    key: &'static str,
    /// How many are left out; of the first rows, how many are read and of how many.
    counts: Vec<usize>,
    /// The layout writes it itself: only the note repeats it.
    drawn: bool,
}

/// What a layout left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cuts(Vec<Cut>);

fn whole(n: usize, lang: &str) -> String {
    local_num(&fmt_fixed(n as f64, 0), lang)
}

impl Cut {
    fn counts(&self, lang: &str) -> Vec<String> {
        self.counts.iter().map(|n| whole(*n, lang)).collect()
    }

    fn text(&self, lang: &str) -> String {
        let c = self.counts(lang);
        if self.drawn {
            return fill(lang, self.key, &c.iter().map(String::as_str).collect::<Vec<_>>());
        }
        fill(lang, self.key, &[&c.join(" / ")])
    }

    /// Its numbers alone, for a visual too narrow for the words (cut words would lose them).
    fn short(&self, lang: &str) -> String {
        let c = self.counts(lang).join(" / ");
        if self.key == FIRST_ROWS {
            c
        } else {
            format!("+{c}")
        }
    }
}

impl Cuts {
    /// `n` things are left out, in the words of phrase `key` (its `{0}` their number).
    pub(crate) fn add(&mut self, key: &'static str, n: usize) {
        if n > 0 {
            self.0.push(Cut {
                key,
                counts: vec![n],
                drawn: false,
            });
        }
    }

    /// The layout writes phrase `key` with `counts` itself.
    pub(crate) fn drawn(&mut self, key: &'static str, counts: &[usize]) {
        self.0.push(Cut {
            key,
            counts: counts.to_vec(),
            drawn: true,
        });
    }

    /// There is nothing to draw: no value, or (`low`) none above zero where only those are drawn.
    pub(crate) fn nothing(&mut self, low: bool) {
        self.drawn(if low { NONE_ABOVE } else { NO_VALUE }, &[]);
    }

    /// Why there is nothing to draw, when the layout found so.
    fn why(&self) -> Option<&'static str> {
        let l = self.0.iter().map(|c| c.key);
        l.into_iter().find(|k| [NO_VALUE, NONE_ABOVE].contains(k))
    }

    /// Whether the layout found nothing to draw.
    pub(crate) fn empty(&self) -> bool {
        self.why().is_some()
    }

    /// A `w`×`h` visual that draws nothing (`prims` empty) says why in its middle: no value, or no
    /// room for them (said there only where the words are whole).
    pub(crate) fn say_empty(&mut self, prims: &mut Vec<Prim>, k: &Look, lang: &str, w: f64, h: f64) {
        if !prims.is_empty() || !w.is_finite() || !h.is_finite() {
            return;
        }
        let why = self.why();
        if why.is_none() {
            self.drawn(NO_ROOM, &[]);
        }
        let s = fit(word(lang, why.unwrap_or(NO_ROOM)), k.name, w - 2.0 * PAD);
        if s.is_empty() || h < 24.0 || (why.is_none() && s.ends_with('…')) {
            return;
        }
        k.push_card(prims, w, h);
        prims.push(text(w / 2.0, h / 2.0, s, k.name, k.text, "middle", 0.0));
    }

    /// Only the first `read` rows are read, of `all` when that is known.
    pub(crate) fn rows(&mut self, read: usize, all: Option<usize>) {
        self.0.insert(
            0,
            Cut {
                key: FIRST_ROWS,
                counts: std::iter::once(read).chain(all).collect(),
                drawn: false,
            },
        );
    }

    /// The height left to the drawing in a visual `h` high.
    pub(crate) fn room(&self, h: f64) -> f64 {
        if h >= LEAST && !self.empty() && self.0.iter().any(|c| !c.drawn) {
            h - ROW
        } else {
            h
        }
    }

    /// Says what is left out under the drawing `prims`, laid out [`Cuts::room`] high in a `w`×`h`
    /// visual, whose card it lengthens.
    pub(crate) fn say(&self, prims: &mut Vec<Prim>, k: &Look, lang: &str, w: f64, h: f64) {
        for p in prims.iter_mut().take(1) {
            // the card behind the whole drawing, not one of a visual's own cards
            if let Prim::Rect {
                w: wide,
                h: high,
                deco,
                ..
            } = p
                && deco.role == "card"
                && *wide == r2(w - 2.0)
                && *high == r2(h - ROW - 2.0)
            {
                *high += ROW;
            }
        }
        let join = |f: &dyn Fn(&Cut) -> String| -> String {
            let l: Vec<String> = self.0.iter().filter(|c| !c.drawn).map(f).collect();
            l.join(" · ")
        };
        let wide = |s: &str| width_units(s) as f64 * k.tick * 0.55;
        let room = w - 2.0 * PAD;
        let mut s = join(&|c| c.text(lang));
        if wide(&s) > room {
            s = join(&|c| c.short(lang));
        }
        if wide(&s) > room {
            let n = (room / (k.tick * 0.55)).floor().max(0.0) as usize;
            s = if n < 2 { String::new() } else { clip_to(&s, n) };
        }
        if !s.is_empty() {
            prims.push(text(PAD, h - PAD - 1.0, s, k.tick, k.text, "start", 0.0));
        }
    }

    /// What is left out, in English, for the visual's note; `None` when nothing is.
    pub fn note(&self) -> Option<String> {
        let l: Vec<String> = self.0.iter().map(|c| c.text("en")).collect();
        (!l.is_empty()).then(|| l.join("; "))
    }
}

/// What dataset `ds` leaves unread, as a layout's input says it (`unread`); `None` for a whole one.
pub(crate) fn unread_value(ds: &Dataset) -> Option<Value> {
    (ds.truncated && !ds.fake).then(|| json!({"all": ds.total_rows}))
}

/// How many rows of a layout's input are read, and of how many, when some are not: those past
/// `max`, or past those the data gives (the input's `unread`: `{all}`, the rows of the whole
/// result, null when they are not counted).
pub(crate) fn unread(input: &Value, max: usize) -> Option<(usize, Option<usize>)> {
    // the matrix's layout takes the rows it shows (`body`)
    let given = input.get("rows").or_else(|| input.get("body"));
    let rows = given.and_then(Value::as_array).map_or(0, Vec::len);
    unread_of(input, rows, max)
}

/// [`unread`] of an input that gives `rows` rows.
pub(crate) fn unread_of(input: &Value, rows: usize, max: usize) -> Option<(usize, Option<usize>)> {
    let left = input.get("unread").filter(|u| u.is_object());
    if left.is_none() && rows <= max {
        return None;
    }
    let all = match left {
        Some(u) => u
            .get("all")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok()),
        None => Some(rows),
    };
    Some((rows.min(max), all))
}
