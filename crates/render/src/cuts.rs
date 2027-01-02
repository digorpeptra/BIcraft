//! What one of BIcraft's own visuals does not draw past its limits, counted by its layout and said
//! in one line under it, in the words the built-in charts use ("First rows only: 1,000 / 5,000",
//! "Negative values not drawn: 3"). The line is drawn alike by the visual in Power BI
//! (`crates/engine/src/visual_runtime/cuts.ts`, the TypeScript twin); the same words in English are
//! the visual's note in `report.render`'s answer. A visual with nothing to draw says why in its
//! middle ("No values to draw."). Every limit is in docs/dev/render.md, "Limits of BIcraft's own visuals".
//! Role: format visual warning

use serde_json::{Value, json};

use crate::chart_pack::fit;
use crate::data::Dataset;
use crate::look::{Look, clip_to, width_units};
use crate::spec::{Prim, fmt_fixed, local_num, r2, text};
use crate::visual_words::{fill, word};
use crate::zones::Notice;

/// Most rows one of BIcraft's visuals reads: the most Power BI gives a visual in one data view.
pub const MAX_ROWS: usize = 30_000;
/// The height the line takes from the drawing.
pub const ROW: f64 = 14.0;
/// The least height of a visual that has room for the line and a drawing over it.
const LEAST: f64 = 72.0;
/// From the visual's edges to the line.
const PAD: f64 = 8.0;
/// The smallest visual that draws its data whatever they are (docs/dev/render.md "In a small place"): one under it
/// that draws none of them says that it has no room.
const SMALLEST: [f64; 2] = [120.0, 80.0];
/// The smallest text the words are written in.
const LEAST_TEXT: f64 = 7.0;
/// From a line of the words in the middle to the next, in text sizes.
const LINE: f64 = 1.3;

const SUMS: &str = "Sums that may not be the true total: {0}";
/// The same where its words have no room: a number alone would say nothing.
const SUMS_SHORT: &str = "Approximate total";
/// Most measures of the input's `notAdding` read.
const MAX_SUMS: usize = 64;
const FIRST_ROWS: &str = "First rows only: {0}";
const UNIT: &str = "One icon for {0}";
const NO_VALUE: &str = "No values to draw.";
const NONE_ABOVE: &str = "No value above zero to draw.";
const NO_ROOM: &str = "Not enough room to draw.";

/// The least of a name that is shown cut, with its bracket and its ellipsis (in letters).
const LEAST_NAME: usize = 7;

/// One thing left out.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cut {
    key: &'static str,
    /// How many are left out; of the first rows, how many are read and of how many.
    counts: Vec<usize>,
    /// The layout writes it itself: only the note repeats it.
    drawn: bool,
    /// The items in view of a visual that scrolls: the first, the last and how many there are
    /// (then `counts` are those out of view).
    seen: Option<[usize; 3]>,
    /// The first of the things left out by their names, written after their number.
    names: Vec<String>,
    /// What the phrase says in the place of a number: nothing is left out.
    said: Option<String>,
}

/// Most of the things left out named on the line, and in the note.
const NAMED: usize = 3;
const NOTED: usize = 10;

/// What a layout left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cuts(Vec<Cut>);

/// `s` on lines at most `room` wide, broken between its words, or between the letters of a language
/// that writes no space; `None` when a word is wider.
fn lines(s: &str, size: f64, room: f64) -> Option<Vec<String>> {
    let spaced = s.contains(' ');
    let words: Vec<String> = if spaced {
        s.split(' ').map(str::to_string).collect()
    } else {
        crate::breaks::parts(s).into_iter().map(String::from).collect()
    };
    let wide = |s: &str| width_units(s) as f64 * size * 0.55 > room;
    let mut out = Vec::new();
    let mut line = String::new();
    for w in words {
        if wide(&w) {
            return None;
        }
        let gap = if spaced && !line.is_empty() { " " } else { "" };
        let next = format!("{line}{gap}{w}");
        if wide(&next) {
            out.push(std::mem::replace(&mut line, w));
        } else {
            line = next;
        }
    }
    out.push(line);
    Some(out)
}

fn whole(n: usize, lang: &str) -> String {
    local_num(&fmt_fixed(n as f64, 0), lang)
}

impl Cut {
    /// Whether it says what an option set lacks, in words without a number.
    fn need(&self) -> bool {
        !self.key.contains("{0}")
    }

    fn counts(&self, lang: &str) -> Vec<String> {
        self.counts.iter().map(|n| whole(*n, lang)).collect()
    }

    /// Its words, with the first `names` names of what is left out.
    fn text(&self, lang: &str, names: usize) -> String {
        if let Some(s) = &self.said {
            return fill(lang, self.key, &[s]);
        }
        if let Some(seen) = self.seen {
            return fill(
                lang,
                self.key,
                &seen.map(|n| whole(n, lang)).each_ref().map(String::as_str),
            );
        }
        let c = self.counts(lang);
        if self.drawn {
            return fill(lang, self.key, &c.iter().map(String::as_str).collect::<Vec<_>>());
        }
        self.with_names(fill(lang, self.key, &[&c.join(" / ")]), names)
    }

    /// `s` and the first `n` names in brackets ("Places not found: 2 (Atlantis, Utopia)").
    fn with_names(&self, s: String, n: usize) -> String {
        if self.names.is_empty() || n == 0 {
            return s;
        }
        let more = if self.names.len() > n { ", …" } else { "" };
        let l: Vec<&str> = self.names.iter().take(n).map(String::as_str).collect();
        format!("{s} ({}{more})", l.join(", "))
    }

    /// Its numbers alone, for a visual too narrow for the words (cut words would lose them).
    fn short(&self, lang: &str) -> String {
        let c = self.counts(lang).join(" / ");
        if self.need() || self.said.is_some() {
            self.text(lang, 0)
        } else if self.key == SUMS {
            word(lang, SUMS_SHORT).to_string()
        } else if self.key == FIRST_ROWS {
            c
        } else {
            format!("+{c}")
        }
    }
}

impl Cuts {
    /// `n` things are left out, in the words of phrase `key` (its `{0}` their number; without one it
    /// says what an option set lacks).
    pub(crate) fn add(&mut self, key: &'static str, n: usize) {
        if n > 0 {
            self.0.push(Cut {
                said: None,
                key,
                counts: vec![n],
                drawn: false,
                seen: None,
                names: Vec::new(),
            });
        }
    }

    /// [`Cuts::add`], said before the rest: names at the end of the line are cut first.
    pub(crate) fn first(&mut self, key: &'static str, n: usize) {
        let before = self.0.len();
        self.add(key, n);
        if self.0.len() > before {
            self.0.rotate_right(1);
        }
    }

    /// The things named are left out, in the words of phrase `key` (its `{0}` their number).
    pub(crate) fn named(&mut self, key: &'static str, names: Vec<String>) {
        self.add(key, names.len());
        if let (false, Some(c)) = (names.is_empty(), self.0.last_mut()) {
            let short = |s: &String| clip_to(&crate::value_icons::bare(s), 40);
            c.names = names.iter().take(NOTED + 1).map(short).collect();
        }
    }

    /// The visual adds rows up (`added`): the measures its input says do not add up (`notAdding`) are named
    /// (`sums` of cuts.ts).
    pub(crate) fn sums(&mut self, input: &Value, added: bool) {
        let names = input.get("notAdding").and_then(Value::as_array);
        let text = |v: &Value| v.as_str().map(str::to_string);
        if let (true, Some(l)) = (added, names) {
            self.named(SUMS, l.iter().take(MAX_SUMS).filter_map(text).collect());
        }
    }

    /// Items `first` to `last` of `all` are in view of a reader who scrolls, in the words of phrase
    /// `key` (`counted` of scroll.ts).
    pub(crate) fn seen(&mut self, key: &'static str, first: usize, last: usize, all: usize) {
        self.0.push(Cut {
            said: None,
            key,
            counts: vec![all.saturating_sub(last.saturating_sub(first) + 1)],
            drawn: false,
            seen: Some([first, last, all]),
            names: Vec::new(),
        });
    }

    /// The layout writes phrase `key` with `counts` itself.
    pub(crate) fn drawn(&mut self, key: &'static str, counts: &[usize]) {
        self.0.push(Cut {
            said: None,
            key,
            counts: counts.to_vec(),
            drawn: true,
            seen: None,
            names: Vec::new(),
        });
    }

    /// There is nothing to draw: no value, or (`low`) none above zero where only those are drawn.
    pub(crate) fn nothing(&mut self, low: bool) {
        self.drawn(if low { NONE_ABOVE } else { NO_VALUE }, &[]);
    }

    /// What one icon of a pictogram stands for: `n` of measure `name`.
    pub(crate) fn unit(&mut self, n: f64, name: &str, lang: &str) {
        let n = local_num(&crate::spec::fmt_auto(n), lang);
        let name = clip_to(name.trim(), 60);
        self.0.push(Cut {
            said: Some(if name.is_empty() {
                n
            } else {
                format!("{n} ({name})")
            }),
            key: UNIT,
            counts: Vec::new(),
            drawn: false,
            seen: None,
            names: Vec::new(),
        });
    }

    /// Takes it back: no pictogram is drawn.
    pub(crate) fn no_unit(&mut self) {
        self.0.retain(|c| c.said.is_none());
    }

    /// Whether phrase `key` is among what is said.
    pub(crate) fn has(&self, key: &str) -> bool {
        self.0.iter().any(|c| c.key == key)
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

    /// Whether a `w`×`h` visual has no room for its `items` rows: it is under the smallest size and
    /// none of its marks is of the data (`drawn`).
    pub(crate) fn unplaced(&self, drawn: bool, items: usize, w: f64, h: f64) -> bool {
        !drawn && items > 0 && !self.empty() && (w < SMALLEST[0] || h < SMALLEST[1])
    }

    /// A `w`×`h` visual that draws nothing (`prims` empty) says why in its middle: no value, or no
    /// room for its `items` rows. The words go on several lines, then smaller; where they have no
    /// room either, the rows not drawn are counted ("+250").
    pub(crate) fn say_empty(
        &mut self,
        prims: &mut Vec<Prim>,
        k: &Look,
        lang: &str,
        (w, h): (f64, f64),
        items: usize,
    ) {
        if !prims.is_empty() || !w.is_finite() || !h.is_finite() {
            return;
        }
        let why = self.why();
        if why.is_none() {
            self.drawn(NO_ROOM, &[]);
        }
        let words = word(lang, why.unwrap_or(NO_ROOM));
        let room = w - 2.0 * PAD;
        let fits = [k.name, k.tick].into_iter().find_map(|size| {
            let l = lines(words, size, room)?;
            (l.len() as f64 * size * LINE <= h - 4.0).then_some((l, size))
        });
        let (l, size) = fits.unwrap_or_else(|| {
            let s = if why.is_some() {
                fit(words, k.tick, room)
            } else if items > 0 {
                Some(format!("+{}", whole(items, lang)))
                    .filter(|s| width_units(s) as f64 * k.tick * 0.55 <= w - 4.0)
                    .unwrap_or_else(|| "+".to_string())
            } else {
                String::new()
            };
            (vec![s], k.tick)
        });
        // (under a title of two lines there may be ten pixels: the words are as small as can be read)
        let (size, least) = k.since((size.min(h - 2.0), LEAST_TEXT), (size, size));
        if l.iter().all(String::is_empty) || size < least || h + 0.001 < size + 2.0 {
            return;
        }
        k.push_card(prims, w, h);
        let mid = (l.len() as f64 - 1.0) / 2.0;
        for (i, s) in l.into_iter().enumerate() {
            let y = h / 2.0 + (i as f64 - mid) * size * LINE;
            prims.push(text(w / 2.0, y, s, size, &k.text, "middle", 0.0));
        }
    }

    /// Only the first `read` rows are read, of `all` when that is known.
    pub(crate) fn rows(&mut self, read: usize, all: Option<usize>) {
        self.0.insert(
            0,
            Cut {
                said: None,
                key: FIRST_ROWS,
                counts: std::iter::once(read).chain(all).collect(),
                drawn: false,
                seen: None,
                names: Vec::new(),
            },
        );
    }

    /// The height left to the drawing in a visual `h` high.
    pub(crate) fn room(&self, h: f64, zone: Option<&Notice>) -> f64 {
        let (high, row) = zone.map_or((h, ROW), |z| (z.area[3], z.row));
        if high >= LEAST && !self.empty() && self.0.iter().any(|c| !c.drawn) {
            h - row
        } else {
            h
        }
    }

    /// Says what is left out under the drawing `prims`, laid out [`Cuts::room`] high in a `w`×`h`
    /// visual, whose card it lengthens.
    pub(crate) fn say(
        &self,
        prims: &mut Vec<Prim>,
        k: &Look,
        lang: &str,
        (w, h): (f64, f64),
        zone: Option<&Notice>,
    ) {
        for p in prims.iter_mut().take(usize::from(zone.is_none())) {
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
        let room = zone.map_or(w - 2.0 * PAD, |z| z.area[2] - 2.0 * z.margin);
        let mut s = join(&|c| c.text(lang, NAMED));
        // (names are cut before a number is)
        if wide(&s) > room
            && !(self.0.iter().any(|c| !c.names.is_empty()) && wide(&join(&|c| c.text(lang, 0))) <= room)
        {
            s = join(&|c| c.short(lang));
        }
        if wide(&s) > room {
            let n = (room / (k.tick * 0.55)).floor().max(0.0) as usize;
            let bare = join(&|c| c.text(lang, 0));
            // (a name of which a letter or two is left says less than none)
            s = if n < 2 {
                String::new()
            } else if s != bare && wide(&bare) <= room && n < width_units(&bare) + LEAST_NAME {
                bare
            } else {
                clip_to(&s, n)
            };
        }
        if s.is_empty() {
            return;
        }
        let (x, y) = match zone {
            None => (PAD, h - PAD - 1.0),
            Some(z) => {
                let b = z.band();
                let x = b[0] + z.margin + (room - wide(&s)).max(0.0) * z.align;
                (x, b[1] + b[3] / 2.0)
            }
        };
        prims.push(text(x, y, s, k.tick, &k.text, "start", 0.0));
    }

    /// What is left out, in English, for the visual's note; `None` when nothing is.
    pub fn note(&self) -> Option<String> {
        let l: Vec<String> = self
            .0
            .iter()
            .filter(|c| c.said.is_none())
            .map(|c| c.text("en", NOTED))
            .collect();
        (!l.is_empty()).then(|| l.join("; "))
    }
}

/// What dataset `ds` leaves unread, as a layout's input says it (`unread`); `None` for a whole one.
pub(crate) fn unread_value(ds: &Dataset) -> Option<Value> {
    ds.truncated.then(|| json!({"all": ds.total_rows}))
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
