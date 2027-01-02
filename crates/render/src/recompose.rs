//! A page without a mobile layout, laid out again for a phone (docs/dev/browser-app.md, "On a phone"): one
//! column as wide as the phone canvas, in the order one reads the page, small figures side by side, each
//! visual as high as its content needs, the decoration left out. A derived snapshot, as focus mode's page:
//! nothing is written in the report.
//!
//! Role: transform report page (ui)
//!
//! - **The ground** ([`Ground`]) is what the page draws under its visuals, its picture and its shapes. The
//!   part of one colour a visual stands on is its panel: what shared a panel stays together, on that
//!   colour, and the picture itself goes.
//! - **Blocks** ([`blocks`]): a figure is often several text boxes, its name over it and a note under it,
//!   with a small curve; they stay one tile. A title written over a chart stays with it.
//! - **Order** ([`reading_order`]): the page is cut where nothing is drawn, across then down. The figures
//!   and the slicers go before the first large visual, notes at the foot of the page last.
//! - **Heights** follow the data ([`height`]): a bar for each category, a line for each row.
//! - A slicer that is a list becomes its drop-down box, whose values open in a sheet
//!   (`bicraft-ui`, `phone::tapped`).

use crate::{Assets, Font, FontBook, RenderOptions};
use serde_json::{Map, Value, json};

/// The width of the recomposed page (report pixels): the phone canvas's.
const WIDTH: f64 = crate::phone::WIDTH;
/// Room around the page, and between two visuals.
const EDGE: f64 = 12.0;
const GAP: f64 = 8.0;
/// Most visuals of a page looked at, and most cuts inside one another.
const MAX_VISUALS: usize = 500;
const MAX_CUTS: usize = 24;
/// The height the page stops at: the largest a page is drawn.
const MAX_HEIGHT: f64 = 19_000.0;
/// The least text sizes (points): of what is read, and of a visual's title.
const TEXT_PT: f64 = 10.0;
const TITLE_PT: f64 = 12.0;
const TITLE_MOST: f64 = 14.0;
/// The most a text is written in: a figure in a tile, the headline, a sentence.
const TILE_PT: f64 = 22.0;
const HEADLINE_PT: f64 = 40.0;
const SENTENCE_PT: f64 = 17.0;
/// Room inside a panel, and the round of its corners.
const PAD: f64 = 10.0;
const ROUND: f64 = 10.0;
/// The scale the ground is drawn at to be read.
const GROUND: f32 = 0.25;
/// A panel under this share of the page is a chip under one text, not a place for several.
const CHIP: f64 = 0.012;
/// What marks a panel's own drawing, which is no visual of the report.
pub const PANEL: &str = "phone_panel";
/// Where the first figure and what goes with it end on the page, and where the middle of the row of pills under
/// it is ([`make_room`]).
const LEAD: &str = "phone_lead";
pub const PILLS: &str = "phone_pills";
/// The room of that row (report pixels): a thumb's, on the narrowest phone.
const PILLS_H: f64 = 50.0;
/// The farthest under the first figure that row is: past it, it goes at the top of the page.
const PILLS_AWAY: f64 = 170.0;
/// The title written over a drawing.
pub const TITLE: &str = "phone_title";

/// What a visual is on a phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    /// A small curve or bar without words, beside a figure.
    Spark,
    Figure,
    Slicer,
    Button,
    Large,
}

struct Item<'a> {
    v: &'a Value,
    kind: Kind,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// The colour drawn right under it alone.
    chip: Option<String>,
    /// The panel it stands on; `None`: the page itself, or a ground of its own.
    panel: Option<usize>,
    /// The background it paints is its panel's.
    bare: bool,
    /// Its paragraphs, measured.
    lines: Vec<Paragraph>,
    /// How wide its title is, for a text one pixel high.
    title: f64,
}

/// A paragraph: its size in points and how wide each of its words is, for a text one pixel high.
struct Paragraph {
    pt: f64,
    words: Vec<f64>,
}

/// The paragraphs of text box `v` as the renderer's faces write them.
fn measured(v: &Value, fonts: &FontBook) -> Vec<Paragraph> {
    list(v, "/text/paragraphs")
        .iter()
        .take(200)
        .map(|p| {
            let runs = list(p, "/runs");
            let largest = runs.iter().map(|r| num(r, "font_size")).fold(0.0, f64::max);
            let pt = if largest > 0.0 { largest } else { TEXT_PT };
            let mut words: Vec<f64> = Vec::new();
            let mut joins = false;
            for r in runs.iter().take(200) {
                let family = text(r, "font_family");
                let low = family.to_ascii_lowercase();
                let weight = if is(r, "/bold") || (low.contains("bold") && !low.contains("semi")) {
                    700
                } else if low.contains("semibold") {
                    600
                } else if low.contains("light") {
                    300
                } else {
                    400
                };
                let family = if family.is_empty() { "Segoe UI" } else { family };
                let font = Font::new(family, 100.0).weight(weight);
                let all = text(r, "text");
                let own = num(r, "font_size");
                let part_of = if own > 0.0 { own / pt } else { 1.0 };
                for (k, part) in all.split(' ').take(2000).enumerate() {
                    let w = f64::from(fonts.measure(&font, part)) / 100.0 * part_of;
                    match words.last_mut() {
                        Some(last) if k == 0 && joins => *last += w,
                        _ => words.push(w),
                    }
                }
                joins = true;
            }
            Paragraph { pt, words }
        })
        .collect()
}

/// What a text box keeps clear at its sides, and a little for the rounding of its words.
const INSET: f64 = 18.0;
/// How wide the title of `v` is, for a text one pixel high.
fn title_width(v: &Value, fonts: &FontBook) -> f64 {
    let own = v.pointer("/format/title").unwrap_or(&Value::Null);
    let words = [text(own, "text"), text(v, "title"), text(v, "auto_title")];
    let words = words.into_iter().find(|t| !t.is_empty()).unwrap_or("");
    let font = Font::new("Segoe UI", 100.0).weight(600);
    f64::from(fonts.measure(&font, words)) / 100.0
}

/// The room of a space, for a text one pixel high.
const SPACE: f64 = 0.27;

impl Paragraph {
    /// How many lines `width` wide it takes at `px`.
    fn lines(&self, px: f64, width: f64) -> f64 {
        let (mut n, mut at) = (1.0, 0.0);
        for w in &self.words {
            let w = w * px;
            // (a word longer than the line is cut in several)
            n += (w / width - 0.05).max(0.0).floor().min(20.0);
            if at > 0.0 && at + SPACE * px + w > width {
                n += 1.0;
                at = w;
            } else {
                at += w + if at > 0.0 { SPACE * px } else { 0.0 };
            }
        }
        n
    }

    fn width(&self) -> f64 {
        self.words.iter().sum::<f64>() + SPACE * self.words.len().saturating_sub(1) as f64
    }
}

fn num(v: &Value, k: &str) -> f64 {
    v.get(k)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .unwrap_or(0.0)
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn is(v: &Value, path: &str) -> bool {
    v.pointer(path).and_then(Value::as_bool) == Some(true)
}

fn list<'a>(v: &'a Value, path: &str) -> &'a [Value] {
    v.pointer(path)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Whether a click on `v` does something.
fn acts(v: &Value) -> bool {
    v.pointer("/interaction/button").is_some_and(Value::is_object)
}

/// Whether `v` only turns the page, as the tabs under the report do on a phone.
fn turns(v: &Value) -> bool {
    v.pointer("/interaction/button/kind").and_then(Value::as_str) == Some("PageNavigation")
}

/// The words of a text box, a line for each paragraph with its size in points.
fn paragraphs(v: &Value) -> Vec<(String, f64)> {
    list(v, "/text/paragraphs")
        .iter()
        .take(200)
        .map(|p| {
            let runs = list(p, "/runs");
            let words: String = runs.iter().take(200).map(|r| text(r, "text")).collect();
            let size = runs.iter().map(|r| num(r, "font_size")).fold(0.0, f64::max);
            (words, if size > 0.0 { size } else { TEXT_PT })
        })
        .collect()
}

/// What `v` is on a phone; `None`: decoration, or what the phone has in its own bars.
fn kind_of(v: &Value, page: f64) -> Option<Kind> {
    let ty = text(v, "type");
    Some(match ty {
        "" | "pageNavigator" => return None,
        "shape" | "basicShape" | "image" => {
            let says = is(v, "/shape/text/show_text")
                && v.pointer("/shape/text/text")
                    .and_then(Value::as_str)
                    .is_some_and(|t| !t.trim().is_empty());
            if turns(v) {
                return None;
            } else if acts(v) {
                Kind::Button
            } else if says {
                Kind::Text
            } else {
                // a picture as large as a visual is one: a plan, a photograph
                let area = num(v, "width") * num(v, "height");
                if ty != "image" || !(0.08..0.6).contains(&(area / page.max(1.0))) {
                    return None;
                }
                Kind::Large
            }
        }
        "textbox" => {
            if !paragraphs(v)
                .iter()
                .any(|(t, _)| t.chars().any(char::is_alphanumeric))
            {
                return None;
            }
            Kind::Text
        }
        "actionButton" if turns(v) => return None,
        "actionButton" | "bookmarkNavigator" => Kind::Button,
        "card" | "kpi" | "bicraftCard" => Kind::Figure,
        "cardVisual" if tiles(v) <= 1 => Kind::Figure,
        "slicer" | "listSlicer" | "advancedSlicerVisual" | "textSlicer" => Kind::Slicer,
        _ if num(v, "width") < 230.0
            && num(v, "height") < 90.0
            && !is(v, "/format/title/show")
            && !is(v, "/format/x_axis/show") =>
        {
            Kind::Spark
        }
        _ => Kind::Large,
    })
}

/// The figures a new card shows.
fn tiles(v: &Value) -> usize {
    list(v, "/data/columns")
        .iter()
        .filter(|c| text(c, "kind") != "column")
        .count()
        .max(1)
}

/// Whether a column of `v` groups its rows.
fn groups(v: &Value) -> bool {
    let all = list(v, "/data/columns");
    all.is_empty() || all.iter().any(|c| text(c, "kind") == "column")
}

/// Whether `v` or a group it is in is hidden.
pub fn hidden(all: &[Value], v: &Value) -> bool {
    let mut at = Some(v);
    for _ in 0..32 {
        let Some(now) = at else { return false };
        if is(now, "/hidden") {
            return true;
        }
        let up = text(now, "parent_group");
        at = if up.is_empty() {
            None
        } else {
            all.iter().find(|g| text(g, "name") == up)
        };
    }
    false
}

/// Whether `v` paints a background of its own.
fn painted(v: &Value) -> bool {
    let b = v.pointer("/format/background");
    b.is_some_and(|b| is(b, "/show") && !text(b, "color").is_empty() && num(b, "transparency") < 60.0)
}

/// Whether two colours `#rrggbb` look the same.
fn near(a: &str, b: &str) -> bool {
    let part = |c: &str, i: usize| {
        let hex = c.trim_start_matches('#');
        u8::from_str_radix(hex.get(i..i.checked_add(2)?)?, 16).ok()
    };
    [0, 2, 4].into_iter().all(|i| {
        part(a, i)
            .zip(part(b, i))
            .is_some_and(|(a, b)| a.abs_diff(b) <= 8)
    })
}

/// What the page draws under its visuals, in parts of one colour.
struct Ground {
    width: usize,
    height: usize,
    /// The part each pixel is of.
    part: Vec<usize>,
    /// The colour of each part, and its pixels.
    parts: Vec<([u8; 3], usize)>,
}

impl Ground {
    /// Draws page `page` of `snap` without its visuals, but for its decoration, and cuts it in parts.
    fn read(snap: &Value, page: &Value, assets: &dyn Assets, fonts: &FontBook) -> Option<Ground> {
        let area = num(page, "width") * num(page, "height");
        let all = page.get("visuals")?.as_array()?;
        let decoration: Vec<&Value> = all
            .iter()
            .take(MAX_VISUALS)
            .filter(|v| matches!(text(v, "type"), "shape" | "basicShape" | "image") && !hidden(all, v))
            .filter(|v| kind_of(v, area).is_none())
            .collect();
        let mut bare: Map<String, Value> = page
            .as_object()?
            .iter()
            .filter(|(k, _)| k.as_str() != "visuals")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        bare.insert("visuals".into(), json!(decoration));
        let theme = snap.pointer("/report/theme").cloned().unwrap_or(Value::Null);
        let of = json!({"version": 1, "report": {"theme": theme, "pages": [bare]}});
        let options = RenderOptions {
            scale: GROUND,
            system_fonts: false,
            raw: true,
            badges: false,
            max_pixels: 1_000_000,
            ..RenderOptions::default()
        };
        let img = crate::render_page(&of, 0, assets, fonts, &options).ok()?;
        let (width, height) = (img.width as usize, img.height as usize);
        let colors: Vec<[u8; 3]> = img
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|[r, g, b, _]| [*r, *g, *b])
            .collect();
        if width == 0 || colors.len() != width.checked_mul(height)? {
            return None;
        }
        const NONE: usize = usize::MAX;
        let mut part = vec![NONE; colors.len()];
        let mut parts: Vec<([u8; 3], usize)> = Vec::new();
        let mut next: Vec<usize> = Vec::new();
        let like = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3);
        for start in 0..colors.len() {
            if part.get(start) != Some(&NONE) {
                continue;
            }
            let Some(color) = colors.get(start).copied() else {
                continue;
            };
            let at = parts.len();
            let mut n = 0usize;
            next.push(start);
            while let Some(i) = next.pop() {
                match (part.get_mut(i), colors.get(i)) {
                    (Some(p), Some(c)) if *p == NONE && like(*c, color) => *p = at,
                    _ => continue,
                }
                n = n.saturating_add(1);
                let x = i % width;
                if x > 0 {
                    next.push(i - 1);
                }
                if x + 1 < width {
                    next.push(i + 1);
                }
                next.extend(i.checked_sub(width));
                next.push(i.saturating_add(width));
            }
            parts.push((color, n));
        }
        let mut ground = Ground {
            width,
            height,
            part,
            parts,
        };
        ground.join();
        Some(ground)
    }

    /// Makes one of two parts of one colour that a thin line cuts.
    fn join(&mut self) {
        const THIN: usize = 2;
        let mut to: Vec<usize> = (0..self.parts.len()).collect();
        let large = |g: &Ground, p: usize| g.parts.get(p).is_some_and(|q| q.1 > 200);
        let root = |to: &[usize], mut p: usize| {
            while let Some(q) = to.get(p).copied().filter(|q| *q != p) {
                p = q;
            }
            p
        };
        // how many pixels of each pair face one another across a line
        let mut faced: std::collections::BTreeMap<(usize, usize), usize> = Default::default();
        for at in 0..self.part.len() {
            let Some(p) = self.part.get(at).copied().filter(|p| large(self, *p)) else {
                continue;
            };
            let column = at % self.width;
            for (step, room) in [(1, self.width - column), (self.width, usize::MAX)] {
                if self.part.get(at.saturating_add(step)) == Some(&p) {
                    continue;
                }
                for k in 2..=THIN + 1 {
                    let Some(q) = self.part.get(at.saturating_add(step.saturating_mul(k))) else {
                        break;
                    };
                    let same = self.parts.get(*q).map(|c| c.0) == self.parts.get(p).map(|c| c.0);
                    if k < room && *q != p && same && large(self, *q) {
                        let n = faced.entry((p.min(*q), p.max(*q))).or_default();
                        *n = n.saturating_add(1);
                        break;
                    }
                }
            }
        }
        for ((a, b), n) in faced {
            if n >= 20 {
                let (a, b) = (root(&to, a), root(&to, b));
                if let Some(t) = to.get_mut(a.max(b)) {
                    *t = a.min(b);
                }
            }
        }
        for p in 0..to.len() {
            let r = root(&to, p);
            if r != p {
                let n = self.parts.get(p).map_or(0, |q| q.1);
                if let Some(q) = self.parts.get_mut(r) {
                    q.1 = q.1.saturating_add(n);
                }
            }
        }
        for p in &mut self.part {
            *p = root(&to, *p);
        }
    }

    /// The part most of the rectangle (report pixels) is on.
    fn under(&self, x: f64, y: f64, w: f64, h: f64) -> Option<usize> {
        let k = f64::from(GROUND);
        let mut seen: Vec<(usize, usize)> = Vec::new();
        for i in 0..9 {
            for j in 0..5 {
                let px = (x + w * (f64::from(i) + 0.5) / 9.0) * k;
                let py = (y + h * (f64::from(j) + 0.5) / 5.0) * k;
                if px < 0.0 || py < 0.0 || px as usize >= self.width || py as usize >= self.height {
                    continue;
                }
                let at = (py as usize)
                    .saturating_mul(self.width)
                    .saturating_add(px as usize);
                let Some(p) = self.part.get(at) else { continue };
                match seen.iter_mut().find(|(q, _)| q == p) {
                    Some((_, n)) => *n = n.saturating_add(1),
                    None => seen.push((*p, 1)),
                }
            }
        }
        seen.into_iter().max_by_key(|(_, n)| *n).map(|(p, _)| p)
    }

    /// The colour of the page itself: the one most of its sides and foot have.
    fn base(&self) -> Option<String> {
        let mut seen: Vec<([u8; 3], usize)> = Vec::new();
        let sides = (0..self.height)
            .flat_map(|y| [(0, y), (self.width.saturating_sub(1), y)])
            .chain((0..self.width).map(|x| (x, self.height.saturating_sub(1))));
        for (x, y) in sides {
            let at = y.saturating_mul(self.width).saturating_add(x);
            let Some((c, _)) = self.part.get(at).and_then(|p| self.parts.get(*p)) else {
                continue;
            };
            match seen.iter_mut().find(|(s, _)| s == c) {
                Some((_, n)) => *n = n.saturating_add(1),
                None => seen.push((*c, 1)),
            }
        }
        let ([r, g, b], _) = seen.into_iter().max_by_key(|(_, n)| *n)?;
        Some(format!("#{r:02X}{g:02X}{b:02X}"))
    }

    fn color(&self, part: usize) -> Option<String> {
        let ([r, g, b], _) = self.parts.get(part)?;
        Some(format!("#{r:02X}{g:02X}{b:02X}"))
    }

    /// The share of the page the part takes.
    fn share(&self, part: usize) -> f64 {
        let n = self.parts.get(part).map_or(0, |p| p.1);
        n as f64 / self.part.len().max(1) as f64
    }
}

/// A place on the page: x, y, width, height.
type At = (f64, f64, f64, f64);

/// The rectangles `on` (indices into `all`) in the order one reads them: cut across where a band of the
/// page is empty, else down (from the right on a page that reads so), else by their corners.
fn reading_order(all: &[At], on: Vec<usize>, rtl: bool, depth: usize, out: &mut Vec<usize>) {
    if on.len() < 2 || depth >= MAX_CUTS {
        out.extend(on);
        return;
    }
    let side = |i: &usize, down: bool| {
        all.get(*i).map_or((0.0, 0.0), |t| {
            // (a little of each side may be under its neighbour)
            let (at, size) = if down { (t.1, t.3) } else { (t.0, t.2) };
            let lost = (size * 0.1).min(8.0);
            (at + lost, at + size - lost)
        })
    };
    for down in [true, false] {
        let mut order = on.clone();
        order.sort_by(|a, b| side(a, down).0.total_cmp(&side(b, down).0));
        let mut parts: Vec<Vec<usize>> = Vec::new();
        let mut end = f64::NEG_INFINITY;
        for i in order {
            let (from, to) = side(&i, down);
            match parts.last_mut() {
                Some(p) if from < end => p.push(i),
                _ => parts.push(vec![i]),
            }
            end = end.max(to);
        }
        if parts.len() > 1 {
            if !down && rtl {
                parts.reverse();
            }
            for p in parts {
                reading_order(all, p, rtl, depth + 1, out);
            }
            return;
        }
    }
    let mut order = on;
    order.sort_by(|a, b| match (all.get(*a), all.get(*b)) {
        (Some(a), Some(b)) => a.1.total_cmp(&b.1).then(a.0.total_cmp(&b.0)),
        _ => a.cmp(b),
    });
    out.extend(order);
}

/// How many values the first column of role `role` has.
fn distinct(v: &Value, role: &str) -> usize {
    let at = list(v, "/data/columns")
        .iter()
        .position(|c| text(c, "role") == role);
    let rows = list(v, "/data/rows");
    let Some(at) = at else { return rows.len().max(1) };
    let mut seen: Vec<&Value> = Vec::new();
    for r in rows.iter().take(1000) {
        if let Some(x) = r.get(at)
            && !seen.contains(&x)
        {
            seen.push(x);
            if seen.len() > 60 {
                break;
            }
        }
    }
    seen.len().max(1)
}

/// The height of what stands over a visual's body: its title and subtitle.
fn head(v: &Value) -> f64 {
    // (a report that says nothing of a title has the one its visual makes of its fields, whose categories are on
    // a second line)
    let own = v.pointer("/format/title/show").and_then(Value::as_bool);
    let made = own != Some(false) && text(v, "title").is_empty() && !text(v, "auto_title").is_empty();
    let titled = own == Some(true) || made;
    let sub = titled && is(v, "/format/subtitle/show");
    (if titled { 32.0 } else { 6.0 }) + if sub || made { 24.0 } else { 0.0 }
}

/// The words of `v` as one text, and the size of its largest.
fn words(v: &Value) -> (String, f64) {
    let all = paragraphs(v);
    let size = all.iter().map(|p| p.1).fold(0.0, f64::max);
    let words: Vec<&str> = all.iter().map(|p| p.0.trim()).collect();
    (words.join(" ").trim().to_string(), size)
}

/// Whether a text box is a figure: a few characters written large, a digit among them.
fn is_number(v: &Value) -> bool {
    let (t, size) = words(v);
    size >= 15.0 && t.chars().count() <= 14 && t.chars().any(char::is_numeric)
}

/// The size (points) the words of `it` written at `pt` have on a phone, `width` wide.
fn size_of(it: &Item<'_>, pt: f64, width: f64, headline: bool) -> f64 {
    if !is_number(it.v) {
        return pt.clamp(TEXT_PT, SENTENCE_PT);
    }
    let widest = it.lines.iter().map(Paragraph::width).fold(0.1, f64::max);
    let fits = (width - INSET).max(20.0) / widest * 0.75;
    let most = if headline { HEADLINE_PT } else { TILE_PT };
    pt.min(most).min(fits).max(TEXT_PT)
}

/// The height the words of `it` take `width` wide.
fn words_height(it: &Item<'_>, width: f64, headline: bool) -> f64 {
    let lines: f64 = it
        .lines
        .iter()
        .map(|p| {
            let px = size_of(it, p.pt, width, headline) * 4.0 / 3.0;
            // (a figure is written in the size that holds on one line)
            let n = if is_number(it.v) {
                1.0
            } else {
                p.lines(px, (width - INSET).max(20.0))
            };
            n * px * 1.36
        })
        .sum();
    (lines + 4.0).clamp(16.0, 900.0).round()
}

/// The height the content of a large visual needs over the whole width.
fn height(it: &Item<'_>, width: f64) -> f64 {
    let v = it.v;
    let ty = text(v, "type");
    let rows = list(v, "/data/rows").len() as f64;
    let legend = if is(v, "/format/legend/show") { 24.0 } else { 0.0 };
    let ratio = (width * it.h.max(1.0) / it.w.max(1.0)).round();
    let body = match ty {
        "tableEx" => (28.0 + rows * 25.0 + 34.0).clamp(90.0, 340.0),
        "pivotTable" | "bicraftMatrix" => {
            let deep = distinct(v, "Rows") as f64;
            (54.0 + deep.max(1.0) * 25.0 + 34.0).clamp(110.0, 340.0)
        }
        "barChart" | "clusteredBarChart" | "hundredPercentStackedBarChart" | "funnel" => {
            let series = if ty == "clusteredBarChart" {
                let values = list(v, "/data/columns")
                    .iter()
                    .filter(|c| text(c, "role") == "Y")
                    .count();
                let named = list(v, "/data/columns")
                    .iter()
                    .any(|c| text(c, "role") == "Series");
                if named { distinct(v, "Series") } else { values }
            } else {
                1
            };
            let each = 14.0 + 14.0 * series.clamp(1, 4) as f64;
            // (two bars left by a filter still have room under a title of two lines)
            (distinct(v, "Category") as f64 * each + 34.0).clamp(150.0, 400.0) + legend
        }
        "gauge" | "bicraftGaugeKpi" => 170.0,
        "pieChart" | "donutChart" => 210.0 + legend,
        "treemap" => 210.0,
        "map" | "filledMap" | "azureMap" | "shapeMap" | "bicraftMap" => 270.0,
        "multiRowCard" => (rows.max(1.0) * 64.0).clamp(80.0, 360.0),
        "cardVisual" => {
            let n = tiles(v);
            (n.div_ceil(2) as f64 * 84.0).clamp(84.0, 420.0)
        }
        "image" => return ratio.clamp(60.0, 360.0),
        "bicraftListSlicer" => ratio.clamp(120.0, 260.0),
        t if t.starts_with("bicraft") || t == "decompositionTreeVisual" || t == "keyDriversVisual" => {
            ratio.clamp(230.0, 400.0)
        }
        "scatterChart" => 230.0 + legend,
        _ => 186.0 + legend,
    };
    body + head(v)
}

/// `format` of `o`, made when there is none.
fn format_of(o: &mut Map<String, Value>) -> Option<&mut Map<String, Value>> {
    let f = o.entry("format").or_insert_with(|| json!({}));
    if !f.is_object() {
        *f = json!({});
    }
    f.as_object_mut()
}

/// Sets a text's size to `pt` points at least.
fn at_least(f: &mut Map<String, Value>, part: &str, key: &str, pt: f64) {
    let p = f.entry(part).or_insert_with(|| json!({}));
    if let Some(p) = p.as_object_mut() {
        let now = p.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        if now < pt {
            p.insert(key.into(), json!(pt));
        }
    }
}

/// Whether the categories of `v` follow one another, so that one named in two or three says the others: dates
/// and numbers, or the names of months, of quarters or of days in the language of culture `culture`.
fn follows(v: &Value, culture: &str) -> bool {
    let columns = list(v, "/data/columns");
    let Some(at) = columns.iter().position(|c| text(c, "role") == "Category") else {
        return false;
    };
    let ty = columns
        .get(at)
        .map_or("", |c| text(c, "data_type"))
        .to_ascii_lowercase();
    if matches!(ty.as_str(), "datetime" | "int64") {
        return true;
    }
    let loc = bicraft_locale::Locale::get(culture);
    let same = |a: &str, b: &str| {
        let bare = |t: &str| t.trim_end_matches('.').to_lowercase();
        bare(a) == bare(b)
    };
    let named = |word: &str| {
        let months = loc.months.iter().chain(&loc.months_abbr);
        let genitive = loc.months_genitive.iter().chain(&loc.months_abbr_genitive);
        let days = loc.days.iter().chain(&loc.days_abbr);
        months.chain(genitive).chain(days).any(|m| same(m, word))
    };
    // a year, a month or a quarter with it: `2026-03`, `03/2026`, `T1 2026`
    let dated = |t: &str| {
        t.chars().any(|c| c.is_ascii_digit()) && t.chars().filter(|c| c.is_alphabetic()).count() <= 1
    };
    let mut names = list(v, "/data/rows")
        .iter()
        .take(60)
        .filter_map(|r| r.get(at)?.as_str())
        .peekable();
    names.peek().is_some()
        && names.all(|n| {
            dated(n)
                || n.split([' ', '\u{a0}', '-', '/'])
                    .any(|w| !w.is_empty() && named(w))
        })
}

/// Has the names under chart `v` lie flat on a phone, fewer of them where they follow one another, before any is
/// turned; those turned all the same take the room they need, and leave the rest to the drawing.
pub fn flat_names(v: &mut Value, culture: &str) {
    let (stands, follows) = (stands(v), follows(v, culture));
    if !stands && !follows {
        return;
    }
    if let Some(f) = v.as_object_mut().and_then(format_of)
        && let Some(x) = f.entry("x_axis").or_insert_with(|| json!({})).as_object_mut()
    {
        if stands {
            x.insert("close_labels".into(), json!(true));
        }
        if follows {
            x.insert("fewer_labels".into(), json!(true));
        }
    }
}

/// Whether chart `v` has the names of its categories under it.
fn stands(v: &Value) -> bool {
    let ty = text(v, "type").to_ascii_lowercase();
    let across = ["line", "area", "column", "ribbon", "waterfall"];
    !ty.starts_with("bicraft") && across.iter().any(|k| ty.contains(k))
}

/// The culture of the model of `snap`.
pub fn culture(snap: &Value) -> String {
    let c = snap.pointer("/model/culture").and_then(Value::as_str);
    c.unwrap_or("en-US").to_string()
}

/// Makes the texts of visual `v` large enough to be read on a phone.
pub fn legible(v: &mut Value) {
    let titled = is(v, "/format/title/show");
    let subtitled = is(v, "/format/subtitle/show");
    let Some(f) = v.as_object_mut().and_then(format_of) else {
        return;
    };
    if titled {
        at_least(f, "title", "font_size", TITLE_PT);
    }
    if subtitled {
        at_least(f, "subtitle", "font_size", TEXT_PT);
    }
    for part in ["x_axis", "y_axis", "labels", "legend", "table"] {
        at_least(f, part, "font_size", TEXT_PT);
    }
    at_least(f, "table", "header_font_size", TEXT_PT);
}

/// Gives the categories of chart `v`, `width` wide, the room to stand all in sight rather than scroll, when
/// they are not too many.
pub fn whole(v: &mut Value, width: f64) {
    if !stands(v) {
        return;
    }
    let n = distinct(v, "Category");
    let each = ((width - 95.0).max(60.0) / n.max(1) as f64).floor();
    if each < 5.0 {
        return;
    }
    if let Some(f) = v.as_object_mut().and_then(format_of)
        && let Some(x) = f.entry("x_axis").or_insert_with(|| json!({})).as_object_mut()
    {
        let now = x.get("category_width").and_then(Value::as_f64).unwrap_or(20.0);
        x.insert("category_width".into(), json!(now.min(each)));
    }
}

/// Leaves out the title of visual `v`, written elsewhere; its subtitle takes the place.
pub fn untitled(v: &mut Value) {
    let sub = v.pointer("/format/subtitle").filter(|s| is(s, "/show")).cloned();
    let said = sub.as_ref().map(|s| text(s, "text")).unwrap_or("").to_string();
    let Some(f) = v.as_object_mut().and_then(format_of) else {
        return;
    };
    let shown = f.get("title").is_some_and(|t| is(t, "/show"));
    match sub.filter(|_| shown && !said.is_empty()) {
        Some(s) => f.insert("title".into(), s),
        None => f.insert("title".into(), json!({"show": false})),
    };
    f.insert("subtitle".into(), json!({"show": false}));
    if shown
        && !said.is_empty()
        && let Some(o) = v.as_object_mut()
    {
        o.insert("title".into(), json!(said));
    }
}

/// `it` placed at `at`, its texts large enough to be read.
fn placed(it: &Item<'_>, at: At, z: usize, headline: bool) -> Value {
    let mut out = it.v.clone();
    let ty = text(it.v, "type").to_string();
    let Some(o) = out.as_object_mut() else {
        return out;
    };
    let (x, y, w, h) = at;
    for (k, n) in [("x", x), ("y", y), ("width", w), ("height", h), ("z", z as f64)] {
        o.insert(k.into(), json!(n));
    }
    o.insert("tab_order".into(), json!(z));
    o.insert("parent_group".into(), Value::Null);
    if folds(it.v)
        && let Some(s) = o.get_mut("slicer").and_then(Value::as_object_mut)
    {
        s.insert("mode".into(), json!("dropdown"));
    }
    if let Some(b) = o.get_mut("button").and_then(Value::as_object_mut) {
        let now = b.get("font_size").and_then(Value::as_f64).unwrap_or(0.0);
        b.insert("font_size".into(), json!(now.max(TEXT_PT)));
    }
    if ty == "textbox" {
        for r in runs_of(o) {
            let now = num(r, "font_size");
            let pt = size_of(it, if now > 0.0 { now } else { TEXT_PT }, w, headline);
            if let Some(r) = r.as_object_mut() {
                r.insert("font_size".into(), json!(pt));
            }
        }
    }
    if it.kind == Kind::Large {
        legible(&mut out);
        whole(&mut out, w);
    }
    if let Some(t) = out.pointer_mut("/format/title").and_then(Value::as_object_mut) {
        // on one line, whole when that leaves it readable
        let fits = (w - 24.0).max(40.0) / it.title.max(0.1) * 0.75;
        let now = t.get("font_size").and_then(Value::as_f64).unwrap_or(TITLE_PT);
        t.insert(
            "font_size".into(),
            json!(now.min(TITLE_MOST).min(fits).max(TEXT_PT)),
        );
    }
    let Some(f) = out.as_object_mut().and_then(format_of) else {
        return out;
    };
    // the room at its sides is the phone's to give
    if let Some(p) = f.get_mut("padding").and_then(Value::as_object_mut) {
        for side in p.values_mut() {
            *side = json!(side.as_f64().unwrap_or(0.0).clamp(0.0, PAD));
        }
    }
    // a figure alone as large as its place takes
    if it.kind == Kind::Figure {
        let most = if headline { HEADLINE_PT } else { TILE_PT };
        for part in ["kpi", "labels"] {
            if let Some(size) = f.get_mut(part).and_then(|p| p.get_mut("font_size")) {
                *size = json!(size.as_f64().unwrap_or(most).min(most));
            }
        }
        if let Some(v) = f
            .get_mut("card")
            .and_then(|c| c.get_mut("value")?.get_mut("font_size"))
        {
            *v = json!(v.as_f64().unwrap_or(most).min(most));
        }
    }
    // a new card's figures two to a row
    if it.kind == Kind::Large
        && ty == "cardVisual"
        && let Some(l) = f
            .entry("card")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .and_then(|c| c.entry("layout").or_insert_with(|| json!({})).as_object_mut())
    {
        let n = tiles(it.v);
        l.insert("columns".into(), json!(n.min(2)));
        l.insert("rows".into(), json!(n.div_ceil(2)));
        l.insert("auto_grid".into(), json!(false));
        l.insert("orientation".into(), json!(2));
        if let Some(v) = f
            .get_mut("card")
            .and_then(|c| c.get_mut("value")?.as_object_mut())
        {
            let now = v.get("font_size").and_then(Value::as_f64).unwrap_or(TILE_PT);
            v.insert("font_size".into(), json!(now.min(TITLE_MOST + 2.0)));
        }
    }
    if it.bare {
        f.insert("background".into(), json!({"show": false}));
    }
    if let Some(c) = &it.chip {
        f.insert(
            "background".into(),
            json!({"show": true, "color": c, "transparency": 0}),
        );
    }
    out
}

/// The runs of a text box, to change.
fn runs_of(o: &mut Map<String, Value>) -> Vec<&mut Value> {
    o.get_mut("text")
        .and_then(|t| t.get_mut("paragraphs")?.as_array_mut())
        .into_iter()
        .flatten()
        .take(200)
        .filter_map(|p| p.get_mut("runs")?.as_array_mut())
        .flatten()
        .collect()
}

/// The items of the page, each with the panel it stands on.
fn items<'a>(
    page: &Value,
    all: &'a [Value],
    ground: Option<&Ground>,
    base: &str,
    fonts: &FontBook,
    names: &[&str],
) -> Vec<Item<'a>> {
    let (pw, ph) = (num(page, "width").max(1.0), num(page, "height").max(1.0));
    let of_page = |g: &Ground, p: usize| g.color(p).is_some_and(|c| c.eq_ignore_ascii_case(base));
    // (a page of links to the others is one to read)
    let contents = all.iter().take(MAX_VISUALS).filter(|v| turns(v)).count() > 6;
    all.iter()
        .take(MAX_VISUALS)
        .filter(|v| !hidden(all, v))
        .filter_map(|v| {
            let kind = kind_of(v, pw * ph).or_else(|| {
                (contents && turns(v) && text(v, "type") == "actionButton").then_some(Kind::Button)
            })?;
            // the name of a page beside the picture that turned to it
            if kind == Kind::Text && names.contains(&words(v).0.as_str()) && words(v).1 <= 12.0 {
                return None;
            }
            let (x, y, w, h) = (num(v, "x"), num(v, "y"), num(v, "width"), num(v, "height"));
            let (mut chip, mut panel) = (None, None);
            // (what is painted as its ground is stands on it)
            let own = v.pointer("/format/background/color").and_then(Value::as_str);
            let same = |p: usize| {
                let g = ground.and_then(|g| g.color(p));
                own.zip(g).is_some_and(|(a, b)| near(a, &b))
            };
            let under = ground.and_then(|g| g.under(x, y, w, h));
            let plain = !painted(v) || under.is_some_and(same);
            if plain
                && let Some(g) = ground
                && let Some(mut p) = g.under(x, y, w, h)
            {
                // a colour under this one alone stays under it, and the panel is what is around
                if g.share(p) < CHIP && !of_page(g, p) {
                    // (a number in a dot tells the order of the page, which is this one)
                    if kind == Kind::Text && words(v).0.chars().count() <= 2 {
                        return None;
                    }
                    if g.share(p) * pw * ph > w * h * 0.5 {
                        chip = g.color(p);
                    }
                    p = [
                        (x, y - 14.0, w, 4.0),
                        (x, y + h + 10.0, w, 4.0),
                        (x - 14.0, y, 4.0, h),
                    ]
                    .into_iter()
                    .filter_map(|(x, y, w, h)| g.under(x, y, w, h))
                    .max_by(|a, b| g.share(*a).total_cmp(&g.share(*b)))
                    .unwrap_or(p);
                }
                panel = (g.share(p) >= CHIP && !of_page(g, p)).then_some(p);
            }
            Some(Item {
                v,
                kind,
                x,
                y,
                w,
                h,
                chip,
                panel,
                bare: plain && painted(v),
                lines: measured(v, fonts),
                title: title_width(v, fonts),
            })
        })
        .collect()
}

/// What stays together: a figure with its words, a chart with the title over it.
#[derive(Debug, Clone)]
struct Block {
    /// Text, Figure, Slicer, Button or Large.
    kind: Kind,
    items: Vec<usize>,
    at: At,
    panel: Option<usize>,
    /// The texts written along a drawing's sides.
    marks: Vec<usize>,
}

/// The texts among `small` that run along a side of the drawing at `b`: three at least, narrow, one under
/// the other at its left or right, or one after the other under it.
fn around_drawing(items: &[Item<'_>], small: &[usize], b: At) -> Vec<usize> {
    let (x, y, w, h) = b;
    let side = |i: &usize| -> Option<u8> {
        let t = items.get(*i)?;
        let (cx, cy) = (t.x + t.w / 2.0, t.y + t.h / 2.0);
        if t.kind != Kind::Text || t.w > 150.0 || t.h > 40.0 || is_number(t.v) {
            None
        } else if cy > y && cy < y + h && cx < x + 10.0 && x - t.x - t.w < 40.0 {
            Some(0)
        } else if cy > y && cy < y + h && cx > x + w - 10.0 && t.x - x - w < 40.0 {
            Some(1)
        } else if cx > x - 10.0 && cx < x + w + 10.0 && (-8.0..30.0).contains(&(t.y - y - h)) {
            Some(2)
        } else {
            None
        }
    };
    let mut out = Vec::new();
    for s in 0..3 {
        let on: Vec<usize> = small.iter().copied().filter(|i| side(i) == Some(s)).collect();
        if on.len() >= 3 {
            out.extend(on);
        }
    }
    out
}

/// The rectangle around both.
fn around(a: At, b: At) -> At {
    let (x, y) = (a.0.min(b.0), a.1.min(b.1));
    (
        x,
        y,
        (a.0 + a.2).max(b.0 + b.2) - x,
        (a.1 + a.3).max(b.1 + b.3) - y,
    )
}

/// The part of the narrower of two spans that is in both.
fn shared(a: f64, aw: f64, b: f64, bw: f64) -> f64 {
    ((a + aw).min(b + bw) - a.max(b)).max(0.0) / aw.min(bw).max(1.0)
}

/// The blocks of the page.
fn blocks(items: &[Item<'_>]) -> Vec<Block> {
    let at = |i: usize| {
        items
            .get(i)
            .map_or((0.0, 0.0, 0.0, 0.0), |t| (t.x, t.y, t.w, t.h))
    };
    let number = |i: usize| {
        items
            .get(i)
            .is_some_and(|t| t.kind == Kind::Figure || (t.kind == Kind::Text && is_number(t.v)))
    };
    let mut out: Vec<Block> = Vec::new();
    for (i, t) in items.iter().enumerate() {
        if matches!(t.kind, Kind::Slicer | Kind::Button | Kind::Large) {
            out.push(Block {
                kind: t.kind,
                items: vec![i],
                at: at(i),
                panel: t.panel,
                marks: Vec::new(),
            });
        }
    }
    let large = out.clone();
    let mut small: Vec<usize> = (0..items.len())
        .filter(|i| {
            items
                .get(*i)
                .is_some_and(|t| matches!(t.kind, Kind::Text | Kind::Figure))
        })
        .collect();
    // the marks written beside or under a drawing (its days, its hours) keep their places
    let mut marks: Vec<usize> = Vec::new();
    for b in &mut out {
        if b.kind == Kind::Large {
            let own = around_drawing(items, &small, b.at);
            marks.extend(&own);
            b.marks = own;
        }
    }
    small.retain(|i| !marks.contains(i));
    // a few characters left alone near a drawing say nothing without theirs
    small.retain(|i| {
        let a = at(*i);
        let n = items.get(*i).map_or(0, |t| words(t.v).0.chars().count());
        let near = |b: &Block| {
            b.kind == Kind::Large && {
                let (x, y, w, h) = b.at;
                a.0 + a.2 > x - 60.0 && a.0 < x + w + 60.0 && a.1 + a.3 > y - 60.0 && a.1 < y + h + 40.0
            }
        };
        !(a.2 < 62.0 && n <= 6 && !number(*i) && large.iter().any(near))
    });
    small.sort_by(|a, b| at(*a).1.total_cmp(&at(*b).1).then(at(*a).0.total_cmp(&at(*b).0)));
    let mut stacks: Vec<Block> = Vec::new();
    for (k, &i) in small.iter().enumerate() {
        let a = at(i);
        let panel = items.get(i).and_then(|t| t.panel);
        // a name whose number comes next starts a tile of its own
        let heads = !number(i)
            && small.iter().skip(k + 1).any(|&j| {
                let b = at(j);
                number(j)
                    && b.1 >= a.1 + a.3 * 0.5
                    && b.1 - (a.1 + a.3) < 12.0
                    && shared(a.0, a.2, b.0, b.2) > 0.6
            });
        let to = stacks.iter_mut().rev().find(|s| {
            let b = s.at;
            let has = s.items.iter().any(|j| number(*j));
            let under = a.1 - (b.1 + b.3);
            let beside = a.0 - (b.0 + b.2);
            let below = (-20.0..14.0).contains(&under) && shared(a.0, a.2, b.0, b.2) > 0.6;
            // a unit or a change written right after the number
            let after =
                has && !number(i) && (-20.0..16.0).contains(&beside) && shared(a.1, a.3, b.1, b.3) > 0.8;
            let wide = heads && b.2 > a.2 * 1.5;
            s.panel == panel && (after || (below && !wide && !(has && (heads || number(i)))))
        });
        match to {
            Some(s) => {
                s.items.push(i);
                s.at = around(s.at, a);
                if number(i) {
                    s.kind = Kind::Figure;
                }
            }
            None => stacks.push(Block {
                kind: if number(i) { Kind::Figure } else { Kind::Text },
                items: vec![i],
                at: a,
                panel,
                marks: Vec::new(),
            }),
        }
    }
    // a small curve goes with the figure nearest to it
    for (i, t) in items.iter().enumerate().filter(|(_, t)| t.kind == Kind::Spark) {
        let a = at(i);
        let far = |b: At| {
            let gap = |p: f64, w: f64, q: f64, v: f64| (q - p - w).max(p - q - v).max(0.0);
            gap(a.0, a.2, b.0, b.2) + gap(a.1, a.3, b.1, b.3)
        };
        let to = stacks
            .iter_mut()
            .filter(|s| s.kind == Kind::Figure && s.panel == t.panel)
            .min_by(|a, b| far(a.at).total_cmp(&far(b.at)));
        if let Some(s) = to.filter(|s| far(s.at) < 60.0) {
            s.items.push(i);
            s.at = around(s.at, a);
        }
    }
    // a title over a chart
    for s in stacks {
        let to = out
            .iter_mut()
            .filter(|b| b.kind == Kind::Large && s.kind == Kind::Text && b.panel == s.panel)
            .filter(|b| {
                let gap = b.at.1 - (s.at.1 + s.at.3);
                (-24.0..46.0).contains(&gap)
                    && shared(s.at.0, s.at.2, b.at.0, b.at.2) > 0.6
                    && s.at.2 < b.at.2 * 1.3
            })
            .min_by(|a, b| a.at.1.total_cmp(&b.at.1));
        match to {
            Some(b) => {
                b.at = around(b.at, s.at);
                b.items.extend(s.items);
            }
            None => out.push(s),
        }
    }
    // over a drawing, its title before the legend written at the right of it
    for b in out.iter_mut().filter(|b| b.kind == Kind::Large) {
        let (x, _, w, _) = b.at;
        b.items.sort_by(|i, j| {
            let key = |i: usize| {
                let t = at(i);
                let drawing = items.get(i).is_some_and(|t| t.kind != Kind::Text);
                let right = items.get(i).is_some_and(|t| {
                    list(t.v, "/text/paragraphs")
                        .first()
                        .is_some_and(|p| text(p, "align") == "right")
                });
                (drawing, right || t.0 > x + w * 0.3, t.1)
            };
            let (a, b) = (key(*i), key(*j));
            (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2))
        });
    }
    out
}

/// Where each item of block `b` goes from (`x`, `y`) on, `w` wide, and the block's height.
fn laid(
    items: &[Item<'_>],
    b: &Block,
    (x, y): (f64, f64),
    w: f64,
    headline: bool,
) -> (f64, Vec<(usize, At)>) {
    let mut out = Vec::new();
    let mut down = y;
    let of = |i: &usize| items.get(*i);
    let mut left: Vec<usize> = b.items.clone();
    while !left.is_empty() {
        let Some(first) = left.first().copied().and_then(|i| Some((i, of(&i)?))) else {
            break;
        };
        // what stood on the line of the first
        let line: Vec<usize> = if b.kind == Kind::Figure && first.1.kind != Kind::Spark {
            left.iter()
                .copied()
                .filter(|i| {
                    of(i).is_some_and(|t| {
                        t.kind != Kind::Spark
                            && (*i == first.0
                                || (shared(t.y, t.h, first.1.y, first.1.h) > 0.6
                                    && shared(t.x, t.w, first.1.x, first.1.w) < 0.3))
                    })
                })
                .collect()
        } else {
            vec![first.0]
        };
        left.retain(|i| !line.contains(i));
        let all: f64 = line.iter().filter_map(of).map(|t| t.w).sum();
        let mut across = x;
        let mut high: f64 = 0.0;
        for i in &line {
            let Some(t) = of(i) else { continue };
            let wide = if line.len() == 1 {
                w
            } else {
                (w * t.w / all.max(1.0)).floor()
            };
            let h = match t.kind {
                Kind::Text => words_height(t, wide, headline),
                Kind::Figure => figure_height(t, wide, headline),
                Kind::Spark => (wide * t.h.max(1.0) / t.w.max(1.0)).clamp(24.0, 40.0).round(),
                Kind::Slicer => slicer_height(t.v),
                Kind::Button => 44.0,
                Kind::Large => height(t, wide),
            };
            if t.kind == Kind::Large && !b.marks.is_empty() {
                let (h, places) = with_marks(items, &b.marks, t, (across, down, wide, h));
                out.push((*i, places.0));
                out.extend(places.1);
                high = high.max(h);
                continue;
            }
            out.push((*i, (across, down, wide, h)));
            across += wide;
            high = high.max(h);
        }
        down += high;
    }
    (down - y, out)
}

/// The drawing `t` in `room` with the texts `marks` along its sides, each at the place it points at; those
/// that would touch the one before are left out. The height it all takes.
fn with_marks(items: &[Item<'_>], marks: &[usize], t: &Item<'_>, room: At) -> (f64, (At, Vec<(usize, At)>)) {
    let (x, y, w, h) = room;
    // what is written at its sides stays beside what it is about only at the height it was drawn for
    let beside = |i: &usize| {
        items
            .get(*i)
            .is_some_and(|m| m.y + m.h / 2.0 > t.y && m.y + m.h / 2.0 < t.y + t.h)
    };
    let h = if marks.iter().any(beside) {
        // (or as high as they need to stand one under the other)
        let mut at: Vec<f64> = marks
            .iter()
            .filter(|i| beside(i))
            .filter_map(|i| items.get(*i).map(|m| m.y + m.h / 2.0))
            .collect();
        at.sort_by(f64::total_cmp);
        let gaps = at.windows(2).filter_map(|w| Some(w.get(1)? - w.first()?));
        let least = gaps.filter(|g| *g > 4.0).fold(f64::INFINITY, f64::min);
        let high = TEXT_PT * 4.0 / 3.0 * 1.36 + 4.0;
        (t.h * (high / least).max(1.0)).clamp(60.0, 400.0)
    } else {
        h
    };
    let px = TEXT_PT * 4.0 / 3.0;
    let wide = |m: &Item<'_>| m.lines.iter().map(Paragraph::width).fold(0.0, f64::max) * px + INSET;
    let of = |side: u8| -> Vec<(usize, &Item<'_>)> {
        marks
            .iter()
            .filter_map(|i| Some((*i, items.get(*i)?)))
            .filter(|(_, m)| {
                let (cx, cy) = (m.x + m.w / 2.0, m.y + m.h / 2.0);
                let beside = cy > t.y && cy < t.y + t.h;
                match side {
                    0 => beside && cx < t.x + 10.0,
                    1 => beside && cx > t.x + t.w - 10.0,
                    _ => !beside,
                }
            })
            .collect()
    };
    let gutter = |side: u8| {
        of(side)
            .iter()
            .map(|m| wide(m.1))
            .fold(0.0, f64::max)
            .min(w * 0.45)
    };
    let (left, right) = (gutter(0), gutter(1));
    let under = of(2);
    let foot = if under.is_empty() { 0.0 } else { px * 1.5 + 2.0 };
    let (dx, dw) = (x + left, (w - left - right).max(40.0));
    let mut out = Vec::new();
    let high = px * 1.36 + 4.0;
    for (side, at, room) in [(0, x, left), (1, x + w - right, right)] {
        let mut last = f64::NEG_INFINITY;
        for (i, m) in of(side) {
            let cy = y + (m.y + m.h / 2.0 - t.y) / t.h.max(1.0) * h;
            if cy - last >= high * 0.8 {
                out.push((i, (at, cy - high / 2.0, room, high)));
                last = cy;
            }
        }
    }
    let mut end = f64::NEG_INFINITY;
    let mut all = under;
    all.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
    for (i, m) in all {
        let own = wide(m);
        let cx = dx + (m.x + m.w / 2.0 - t.x) / t.w.max(1.0) * dw;
        let from = (cx - own / 2.0).clamp(x, (x + w - own).max(x));
        if from >= end {
            out.push((i, (from, y + h, own, high)));
            end = from + own;
        }
    }
    (h + foot, ((dx, y, dw, h), out))
}

/// Whether visual `v` shows one figure of the model, which can be asked again under other filters.
pub fn says_figure(v: &Value) -> bool {
    match text(v, "type") {
        "card" => true,
        "cardVisual" => tiles(v) <= 1,
        // (its own trend is its category)
        "kpi" => true,
        // one card: it groups by nothing
        "multiRowCard" => !groups(v),
        _ if text(v.get("chart_pack").unwrap_or(&Value::Null), "kind") == "card" => !groups(v),
        "textbox" => {
            let bound = |p: &Value| list(p, "/runs").iter().any(|r| !text(r, "bound").is_empty());
            is_number(v) && list(v, "/text/paragraphs").iter().any(bound)
        }
        _ => false,
    }
}

/// Leaves a row for the pills of the filters on page `page` of `snap`, laid out for a phone: under its first
/// figure, where nothing is cut, else at its top. What is under it goes down, the panel it crosses grows.
pub fn make_room(snap: &mut Value, page: usize) {
    let Some(p) = snap
        .pointer_mut(&format!("/report/pages/{page}"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let lead = p.get(LEAD).and_then(Value::as_f64);
    let height = p.get("height").and_then(Value::as_f64).unwrap_or(0.0);
    let Some(all) = p.get_mut("visuals").and_then(Value::as_array_mut) else {
        return;
    };
    let end = |v: &Value| num(v, "y") + num(v, "height");
    let panel = |v: &Value| is(v, &format!("/{PANEL}"));
    let first = || {
        let figures = all.iter().filter(|v| says_figure(v));
        figures
            .min_by(|a, b| num(a, "y").total_cmp(&num(b, "y")))
            .map(end)
    };
    let cut = lead.or_else(first).and_then(|from| {
        let mut at = from;
        // (each turn passes one more visual)
        for _ in 0..MAX_VISUALS {
            let across = all
                .iter()
                .filter(|v| !panel(v) && num(v, "y") < at - 1.0 && end(v) > at + 1.0);
            match across.map(end).reduce(f64::max) {
                Some(under) => at = under,
                None => break,
            }
        }
        (at - from <= PILLS_AWAY).then_some(at)
    });
    let at = cut.unwrap_or(0.0);
    for v in all.iter_mut() {
        let (y, h, over) = (num(v, "y"), num(v, "height"), panel(v));
        let Some(o) = v.as_object_mut() else { continue };
        if y >= at - 1.0 {
            o.insert("y".into(), json!(y + PILLS_H));
        } else if over && y + h > at + 1.0 {
            o.insert("height".into(), json!(h + PILLS_H));
        }
    }
    p.insert("height".into(), json!(height + PILLS_H));
    p.insert(PILLS.into(), json!(at + PILLS_H / 2.0));
}

/// `snap` with page `page` laid out again for a phone, without the visuals `out`, which the phone shows
/// otherwise; `None` when the page shows nothing.
pub fn snapshot(
    snap: &Value,
    page: usize,
    assets: &dyn Assets,
    fonts: &FontBook,
    out: &[String],
) -> Option<Value> {
    let p = snap.pointer(&format!("/report/pages/{page}"))?;
    let all = p.get("visuals")?.as_array()?;
    let ground = Ground::read(snap, p, assets, fonts);
    let base = ground
        .as_ref()
        .and_then(Ground::base)
        .unwrap_or_else(|| base_color(snap, p));
    let names: Vec<&str> = list(snap, "/report/pages")
        .iter()
        .map(|p| text(p, "display_name"))
        .filter(|n| !n.is_empty())
        .collect();
    let mut items = items(p, all, ground.as_ref(), &base, fonts, &names);
    items.retain(|i| !out.iter().any(|n| n == text(i.v, "name")));
    if items.is_empty() {
        return None;
    }
    let rtl = all.iter().any(|v| is(v, "/rtl"));
    let blocks = blocks(&items);
    let height = num(p, "height").max(1.0);
    let mut sheet = arranged(&items, &blocks, ground.as_ref(), rtl, height);
    let culture = culture(snap);
    sheet.1.iter_mut().for_each(|v| flat_names(v, &culture));
    let mut done = snap.clone();
    let slot = done
        .pointer_mut(&format!("/report/pages/{page}"))?
        .as_object_mut()?;
    slot.insert("width".into(), json!(WIDTH));
    slot.insert("height".into(), json!(sheet.0.ceil()));
    slot.insert("visuals".into(), Value::Array(sheet.1));
    if let Some(end) = sheet.2 {
        slot.insert(LEAD.into(), json!(end));
    }
    slot.insert("background".into(), json!(base));
    slot.insert("background_transparency".into(), json!(0));
    for k in ["vertical_alignment", "background_image", "wallpaper"] {
        slot.remove(k);
    }
    Some(done)
}

/// Puts the panels of page `page` of `snap` under the visuals of `on`, the page as its author laid it out for
/// phones, in place of the page's picture, which was drawn for the places of the computer.
pub fn grounded(on: &mut Value, snap: &Value, page: usize, assets: &dyn Assets, fonts: &FontBook) {
    let at = format!("/report/pages/{page}");
    let Some(p) = snap.pointer(&at) else { return };
    let pictured = |k: &str| {
        p.get(k)
            .and_then(|v| v.get("image"))
            .is_some_and(Value::is_object)
    };
    if !pictured("background_image") && !pictured("wallpaper") {
        return;
    }
    let Some(all) = p.get("visuals").and_then(Value::as_array) else {
        return;
    };
    let Some(g) = Ground::read(snap, p, assets, fonts) else {
        return;
    };
    let base = g.base().unwrap_or_else(|| base_color(snap, p));
    let Some(slot) = on.pointer_mut(&at).and_then(Value::as_object_mut) else {
        return;
    };
    let width = slot.get("width").and_then(Value::as_f64).unwrap_or(WIDTH);
    let mut panels: Vec<(usize, At)> = Vec::new();
    for v in slot
        .get("visuals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_VISUALS)
    {
        let Some(from) = all.iter().find(|o| text(o, "name") == text(v, "name")) else {
            continue;
        };
        let place = |v: &Value| (num(v, "x"), num(v, "y"), num(v, "width"), num(v, "height"));
        let (x, y, w, h) = place(from);
        let Some(part) = g
            .under(x, y, w, h)
            .filter(|p| g.share(*p) >= CHIP && g.color(*p).as_ref() != Some(&base))
        else {
            continue;
        };
        let here = place(v);
        match panels.iter_mut().find(|p| p.0 == part) {
            Some(p) => p.1 = around(p.1, here),
            None => panels.push((part, here)),
        }
    }
    let mut under: Vec<Value> = Vec::new();
    for (part, (x, y, w, h)) in panels {
        let Some(color) = g.color(part) else { continue };
        // one as wide as the phone goes to its edges, and the first above its top
        let wide = w > width * 0.85;
        let (x, w) = if wide {
            (0.0, width)
        } else {
            ((x - 4.0).max(0.0), w + 8.0)
        };
        let up = if y < 24.0 { y + ROUND * 2.0 } else { 6.0 };
        let mut v = panel_visual(&color, (x, y - up, w, h + up + 6.0), under.len());
        if let Some(o) = v.as_object_mut() {
            o.insert("z".into(), json!(-1e6));
        }
        under.push(v);
    }
    if let Some(visuals) = slot.get_mut("visuals").and_then(Value::as_array_mut) {
        visuals.splice(0..0, under);
    }
    slot.insert("background".into(), json!(base));
    slot.insert("background_transparency".into(), json!(0));
    slot.remove("background_image");
    slot.remove("wallpaper");
}

/// The colour visual `name` of page `page` stands on, its own background left aside.
pub fn ground_of(
    snap: &Value,
    page: usize,
    name: &str,
    assets: &dyn Assets,
    fonts: &FontBook,
) -> Option<String> {
    let p = snap.pointer(&format!("/report/pages/{page}"))?;
    let v = p
        .get("visuals")?
        .as_array()?
        .iter()
        .find(|v| text(v, "name") == name)?;
    let g = Ground::read(snap, p, assets, fonts)?;
    g.color(g.under(num(v, "x"), num(v, "y"), num(v, "width"), num(v, "height"))?)
}

/// The colour of the page itself.
fn base_color(snap: &Value, page: &Value) -> String {
    let clear = num(page, "background_transparency") > 50.0;
    let own = text(page, "background");
    let wall = page.get("wallpaper").map_or("", |w| text(w, "color"));
    let theme = snap
        .pointer("/report/theme")
        .map_or("", |t| text(t, "background"));
    let order = if clear {
        [wall, own, theme]
    } else {
        [own, theme, wall]
    };
    order
        .into_iter()
        .find(|c| !c.is_empty())
        .unwrap_or("#FFFFFF")
        .to_uppercase()
}

/// The units of the page in order: the blocks of one panel together, or a block alone.
fn units(blocks: &[Block], rtl: bool, page: f64) -> Vec<Vec<usize>> {
    let mut all: Vec<(Option<usize>, Vec<usize>, At)> = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        match all.iter_mut().find(|u| u.0.is_some() && u.0 == b.panel) {
            Some(u) => {
                u.1.push(i);
                u.2 = around(u.2, b.at);
            }
            None => all.push((b.panel, vec![i], b.at)),
        }
    }
    let rects: Vec<At> = all.iter().map(|u| u.2).collect();
    let mut order = Vec::new();
    reading_order(&rects, (0..all.len()).collect(), rtl, 0, &mut order);
    let inside: Vec<At> = blocks.iter().map(|b| b.at).collect();
    let mut units: Vec<Vec<usize>> = order
        .into_iter()
        .filter_map(|u| {
            let mut o = Vec::new();
            reading_order(&inside, all.get(u)?.1.clone(), rtl, 0, &mut o);
            Some(o)
        })
        .collect();
    // the figures and the slicers before the first large visual, the notes at the foot last
    let of = |i: &usize| blocks.get(*i);
    let has = |u: &[usize], k: Kind| u.iter().filter_map(of).any(|b| b.kind == k);
    let rank = |u: &Vec<usize>, first: bool| -> u8 {
        let foot = u
            .iter()
            .filter_map(of)
            .all(|b| b.kind == Kind::Text && b.at.1 > page * 0.9);
        if foot {
            4
        } else if first {
            0
        } else if has(u, Kind::Large) || has(u, Kind::Text) {
            3
        } else if has(u, Kind::Figure) {
            1
        } else if has(u, Kind::Slicer) {
            2
        } else {
            3
        }
    };
    let large = units
        .iter()
        .position(|u| has(u, Kind::Large))
        .unwrap_or(units.len());
    let mut ranked: Vec<(u8, usize, Vec<usize>)> = units
        .drain(..)
        .enumerate()
        .map(|(k, u)| (rank(&u, k < large), k, u))
        .collect();
    ranked.sort_by_key(|(r, k, _)| (*r, *k));
    ranked.into_iter().map(|(_, _, u)| u).collect()
}

/// The page: its height and its visuals, each panel's own drawing under what stands on it, and where its first
/// figure ends.
fn arranged(
    items: &[Item<'_>],
    blocks: &[Block],
    ground: Option<&Ground>,
    rtl: bool,
    page: f64,
) -> (f64, Vec<Value>, Option<f64>) {
    let mut out: Vec<Value> = Vec::new();
    let mut y = EDGE;
    let mut headline = true;
    let mut end = None;
    let units = units(blocks, rtl, page);
    // a unit small enough to stand beside its like
    let tile = |u: &[usize]| match u {
        [i] => blocks.get(*i).filter(|b| {
            matches!(b.kind, Kind::Figure | Kind::Button)
                || (b.kind == Kind::Slicer
                    && b.items
                        .iter()
                        .filter_map(|i| items.get(*i))
                        .all(|t| slicer_height(t.v) < 80.0))
        }),
        _ => None,
    };
    let mut k = 0;
    while let Some(u) = units.get(k) {
        if y >= MAX_HEIGHT {
            break;
        }
        // tiles side by side, each on its own panel
        if let Some(first) = tile(u) {
            let lead = first.kind == Kind::Figure && std::mem::take(&mut headline);
            let like: Vec<&Block> = units
                .iter()
                .skip(k)
                .map_while(|v| {
                    tile(v).filter(|b| b.kind == first.kind && b.panel.is_some() == first.panel.is_some())
                })
                .collect();
            let n = if lead { 1 } else { side_by_side(items, &like) };
            let row: Vec<&Block> = units.iter().skip(k).take(n).filter_map(|v| tile(v)).collect();
            y += tiles_row(
                items,
                &row,
                ground,
                rtl,
                (EDGE, y, WIDTH - 2.0 * EDGE),
                lead,
                &mut out,
            ) + GAP;
            if lead {
                end = Some(y);
            }
            k += n.max(1);
            continue;
        }
        k += 1;
        let panel = u.first().and_then(|i| blocks.get(*i)).and_then(|b| b.panel);
        let color = panel.and_then(|p| ground?.color(p));
        // a panel that takes a large part of the page goes from edge to edge
        let bleeds = panel.is_some_and(|p| ground.is_some_and(|g| g.share(p) > 0.2)) && u.len() > 2;
        let (x, w) = if color.is_none() || bleeds {
            (EDGE, WIDTH - 2.0 * EDGE)
        } else {
            (EDGE + PAD, WIDTH - 2.0 * (EDGE + PAD))
        };
        let top = y;
        let slot = out.len();
        if color.is_some() {
            y += PAD;
        }
        let mut j = 0;
        while let Some(b) = u.get(j).and_then(|i| blocks.get(*i)) {
            let like: Vec<&Block> = u
                .iter()
                .skip(j)
                .map_while(|i| blocks.get(*i).filter(|o| o.kind == b.kind))
                .collect();
            if matches!(b.kind, Kind::Figure | Kind::Button) {
                let lead = b.kind == Kind::Figure && std::mem::take(&mut headline);
                let n = if lead { 1 } else { side_by_side(items, &like) };
                let row: Vec<&Block> = u.iter().skip(j).take(n).filter_map(|i| blocks.get(*i)).collect();
                y += tiles_row(items, &row, None, rtl, (x, y, w), lead, &mut out) + GAP;
                if lead {
                    end = Some(y);
                }
                j += n.max(1);
                continue;
            }
            let (h, places) = laid(items, b, (x, y), w, false);
            put(items, places, false, &mut out);
            y += h + GAP;
            j += 1;
        }
        if let Some(c) = color {
            y += PAD - GAP;
            // the first one starts above the page, which cuts its corners
            let up = if bleeds && slot == 0 { ROUND * 2.0 } else { 0.0 };
            let at = if bleeds {
                (
                    0.0,
                    if up > 0.0 { -up } else { top },
                    WIDTH,
                    y - top + if up > 0.0 { up + top } else { 0.0 },
                )
            } else {
                (EDGE, top, WIDTH - 2.0 * EDGE, y - top)
            };
            out.insert(slot, panel_visual(&c, at, slot));
            y += GAP;
        }
    }
    // the layers and the order read are the order drawn
    for (z, v) in out.iter_mut().enumerate() {
        if let Some(o) = v.as_object_mut() {
            o.insert("z".into(), json!(z));
            o.insert("tab_order".into(), json!(z));
        }
    }
    (y, out, end)
}

/// How many of `like` tiles in a row stand side by side: two, or three rather than leave one alone
/// when the words of three leave them room.
fn side_by_side(items: &[Item<'_>], like: &[&Block]) -> usize {
    let short = |b: &&Block| {
        b.items.iter().filter_map(|i| items.get(*i)).all(|t| {
            t.kind == Kind::Spark
                || t.kind == Kind::Figure && !is(t.v, "/format/title/show")
                || t.kind == Kind::Text
                    && t.lines
                        .iter()
                        .all(|p| is_number(t.v) || p.lines(TEXT_PT * 4.0 / 3.0, 84.0) <= 2.0)
        })
    };
    let n = like.len();
    if n % 2 == 1 && n >= 3 && like.iter().take(3).all(short) {
        3
    } else {
        n.min(2)
    }
}

/// Puts the tiles `row` side by side; their height.
fn tiles_row(
    items: &[Item<'_>],
    row: &[&Block],
    ground: Option<&Ground>,
    rtl: bool,
    (x, y, w): (f64, f64, f64),
    headline: bool,
    out: &mut Vec<Value>,
) -> f64 {
    let n = row.len().max(1) as f64;
    let each = ((w - GAP * (n - 1.0)) / n).floor();
    let mut high: f64 = 0.0;
    let mut panels: Vec<(usize, At, String)> = Vec::new();
    // the figures of a row stand on one line, whatever the names over them take
    let before = |b: &Block, w: f64| -> f64 {
        let (_, places) = laid(items, b, (0.0, 0.0), w, headline);
        let figure = |i: usize| {
            items
                .get(i)
                .is_some_and(|t| t.kind == Kind::Figure || is_number(t.v))
        };
        places
            .iter()
            .find(|(i, _)| figure(*i))
            .map_or(0.0, |(_, at)| at.1)
    };
    let inside = |b: &Block| {
        let on = b.panel.is_some() && ground.is_some();
        each - if on { PAD * 1.4 } else { 0.0 }
    };
    let line = row.iter().map(|b| before(b, inside(b))).fold(0.0, f64::max);
    for (k, b) in row.iter().enumerate() {
        let k = if rtl { row.len() - 1 - k } else { k };
        let left = x + k as f64 * (each + GAP);
        let color = b.panel.and_then(|p| ground?.color(p));
        let pad = if color.is_some() { PAD * 0.7 } else { 0.0 };
        let (h, places) = laid(
            items,
            b,
            (left + pad, y + pad + line - before(b, each - 2.0 * pad)),
            each - 2.0 * pad,
            headline,
        );
        let h = h + line - before(b, each - 2.0 * pad);
        if let Some(c) = color {
            panels.push((out.len(), (left, y, each, 0.0), c));
        }
        put(items, places, headline, out);
        high = high.max(h + 2.0 * pad);
    }
    // the panels of a row are as high as its highest
    for (slot, at, c) in panels.into_iter().rev() {
        out.insert(slot, panel_visual(&c, (at.0, at.1, at.2, high), slot));
    }
    high
}

fn put(items: &[Item<'_>], places: Vec<(usize, At)>, headline: bool, out: &mut Vec<Value>) {
    // the title written over a drawing is its own when it opens over the screen
    let drawing = places
        .iter()
        .find(|(i, _)| items.get(*i).is_some_and(|t| t.kind == Kind::Large))
        .map_or(0.0, |(_, at)| at.1);
    let over = places
        .iter()
        .filter(|(_, at)| at.1 + at.3 <= drawing + 1.0)
        .filter_map(|(i, _)| items.get(*i))
        .filter(|t| t.kind == Kind::Text)
        .map(|t| words(t.v))
        .reduce(|a, b| if b.1 > a.1 { b } else { a });
    for (i, at) in places {
        if let Some(t) = items.get(i) {
            let z = out.len();
            let mut v = placed(t, at, z, headline);
            if t.kind == Kind::Large
                && !is(t.v, "/format/title/show")
                && let Some((title, _)) = &over
                && let Some(o) = v.as_object_mut()
            {
                o.insert(TITLE.into(), json!(title));
            }
            out.push(v);
        }
    }
}

/// The drawing of a panel: a box of its colour.
fn panel_visual(color: &str, (x, y, w, h): At, k: usize) -> Value {
    json!({
        "name": format!("bicraft-phone-panel-{k}"), "type": "textbox", PANEL: true,
        "x": x, "y": y, "width": w, "height": h, "parent_group": null, "hidden": false,
        "title": null, "fields": [], "text": {"paragraphs": []},
        "format": {"title": {"show": false},
                   "background": {"show": true, "color": color, "transparency": 0},
                   "border": {"show": false, "radius": ROUND}}
    })
}

fn figure_height(it: &Item<'_>, width: f64, headline: bool) -> f64 {
    let titled = is(it.v, "/format/title/show");
    // (a figure with its trend or its goal needs their room)
    if titled || text(it.v, "type") != "card" {
        return if headline { 150.0 } else { 120.0 };
    }
    let ratio = (width * it.h.max(1.0) / it.w.max(1.0)).round();
    if headline {
        ratio.clamp(92.0, 150.0)
    } else {
        ratio.clamp(70.0, 104.0)
    }
}

/// Whether slicer `v` is a list a phone shows as its drop-down box.
fn folds(v: &Value) -> bool {
    text(v, "type") == "slicer"
        && matches!(
            v.pointer("/slicer/mode")
                .and_then(Value::as_str)
                .unwrap_or("list"),
            "list" | "tile" | "dropdown"
        )
}

fn slicer_height(v: &Value) -> f64 {
    let titled = if is(v, "/format/title/show") { 40.0 } else { 0.0 };
    titled + if folds(v) { 66.0 } else { 104.0 }
}
