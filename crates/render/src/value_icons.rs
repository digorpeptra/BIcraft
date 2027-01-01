//! An icon that goes with a value (docs/formats/visual-identity.md, "Icons"): a wind turbine beside
//! Wind, a warning beside a figure under its target. The icons are chosen by the value itself, never by its
//! rank, so a value keeps its own when the visual is sorted, filtered or refreshed.
//!
//! The layouts know nothing of it but the room: the label of a value with an icon starts with a tag, private
//! characters as wide as the icon, which every layout measures, cuts and places like letters ([`Table::tag`]).
//! Once the drawing is finished [`put`] takes the tags out and draws the icons where they were, or inside the
//! marks or over the figures. An icon is never drawn over a text, outside its mark or outside the visual: it
//! goes before the text does. The TypeScript twin is `crates/engine/src/visual_runtime/value_icons.ts`.
//!
//! Role: render visual png

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Value, json};

use crate::canvas::{Canvas, Rgb};
use crate::direction::Kept;
use crate::identity::{Identity, Mark, Row, em_of};
use crate::look::{Look, clip_to, contrast, width_units};
use crate::pictures::Pic;
use crate::spec::{Prim, r2};

/// The section of the identity that holds the settings.
pub(crate) const SECTION: &str = "icons";
/// Longest list of icons read, in characters: what a text property of a visual is trusted to hold.
pub const MAX_LIST: usize = 30_000;
/// Most values with an icon of their own, and most rules.
pub const MAX_VALUES: usize = 200;
pub const MAX_RULES: usize = 20;
/// Most different values of one drawing that are looked at.
const MAX_SEEN: usize = 5000;
/// The first letter of a tag, and what fills it; between them the value's place in the table.
const TAG: char = '\u{F8FE}';
const FILL: char = '\u{F8FF}';
const FIRST: u32 = 0xE000;
/// The width the layouts give a letter, in parts of the text's size.
const EM: f64 = 0.55;
/// The smallest icon drawn, in pixels.
const LEAST: f64 = 7.0;
/// The sizes tried where the icons are too large for their lines, in parts of the one asked.
const SMALLER: [f64; 3] = [1.0, 0.85, 0.72];
/// Most pairs of an icon and a primitive looked at: a drawing of more has no icons.
const MAX_PAIRS: usize = 8_000_000;
/// Most icons of one drawing.
const MAX_ICONS: usize = 2000;

/// An icon as it is drawn: its path on the 24-unit grid, or an image of one's own, and its own colour ("":
/// none).
#[derive(Debug, Clone, PartialEq)]
struct Drawn {
    art: Arc<str>,
    pic: Option<Arc<Pic>>,
    color: String,
}

/// A rule: the icon of the figures it is true of.
#[derive(Debug, Clone, PartialEq)]
struct Rule {
    test: Test,
    icon: Drawn,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Test {
    Under(f64),
    Over(f64),
    Between(f64, f64),
    UnderTarget,
    OverTarget,
}

impl Test {
    fn of(r: &Value) -> Option<Test> {
        let n = |k: &str| r.get(k).and_then(Value::as_f64).filter(|n| n.is_finite());
        Some(match r.get("if").and_then(Value::as_str)? {
            "under" => Test::Under(n("n")?),
            "over" => Test::Over(n("n")?),
            "between" => {
                let (a, b) = (n("n")?, n("to")?);
                Test::Between(a.min(b), a.max(b))
            }
            "under_target" => Test::UnderTarget,
            "over_target" => Test::OverTarget,
            _ => return None,
        })
    }

    fn holds(self, v: f64, target: Option<f64>) -> bool {
        match self {
            Test::Under(n) => v < n,
            Test::Over(n) => v > n,
            Test::Between(a, b) => v >= a && v <= b,
            Test::UnderTarget => target.is_some_and(|t| v < t),
            Test::OverTarget => target.is_some_and(|t| v > t),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Before,
    After,
    Instead,
    Figure,
    Inside,
}

/// The icons of a visual, as its settings give them.
#[derive(Debug, Clone, PartialEq)]
pub struct Icons {
    of: HashMap<String, Drawn>,
    others: Option<Drawn>,
    rules: Vec<Rule>,
    place: Place,
    /// In parts of the text's size: the icon's side and what is left between it and the text.
    size: f64,
    gap: f64,
    /// Whose colour it takes: `text`, `mark` or `own`.
    ink: &'static str,
    color: String,
    disc: bool,
    disc_color: String,
    /// One icon for so many (0: no pictogram).
    repeat: f64,
}

/// A value as the list knows it: the case and the spaces around it are not told apart, as in DAX.
pub fn key_of(s: &str) -> String {
    s.trim().to_lowercase()
}

/// Whether `d` is a drawing both drawers read: absolute moves, lines, curves and closings.
pub fn is_art(d: &str) -> bool {
    path_of(d, 0.0, 0.0, 1.0).is_some()
}

impl Icons {
    /// The icons identity `id` holds; `None` without one that can be drawn.
    pub(crate) fn of(id: &Identity) -> Option<Arc<Icons>> {
        let list: Value = serde_json::from_str(id.text(SECTION, "list")).ok()?;
        let arts: HashMap<&str, Arc<str>> = list
            .get("art")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .take(MAX_VALUES + MAX_RULES + 1)
            .filter_map(|(n, d)| Some((n.as_str(), d.as_str().filter(|d| is_art(d))?.into())))
            .collect();
        let drawn = |v: &Value| -> Option<Drawn> {
            let pic = match v.get("image").and_then(Value::as_str) {
                Some(name) => Some(Arc::new(Pic::icon(id, name)?)),
                None => None,
            };
            Some(Drawn {
                art: match &pic {
                    Some(_) => "".into(),
                    None => arts.get(v.get("icon")?.as_str()?)?.clone(),
                },
                pic,
                color: v
                    .get("color")
                    .and_then(Value::as_str)
                    .filter(|c| crate::bvis::is_color(c))
                    .map(str::to_ascii_uppercase)
                    .unwrap_or_default(),
            })
        };
        let of: HashMap<String, Drawn> = list
            .get("of")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .take(MAX_VALUES)
            .filter_map(|(k, v)| Some((key_of(k), drawn(v)?)))
            .collect();
        let rules: Vec<Rule> = list
            .get("rules")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_RULES)
            .filter_map(|r| {
                Some(Rule {
                    test: Test::of(r)?,
                    icon: drawn(r)?,
                })
            })
            .collect();
        let others = list.get("others").and_then(drawn);
        if of.is_empty() && others.is_none() && rules.is_empty() {
            return None;
        }
        let part = |key: &str, def: f64| id.num(SECTION, key).unwrap_or(def) / 100.0;
        Some(Arc::new(Icons {
            of,
            others,
            rules,
            place: match id.text(SECTION, "place") {
                "after" => Place::After,
                "instead" => Place::Instead,
                "figure" => Place::Figure,
                "inside" => Place::Inside,
                _ => Place::Before,
            },
            size: part("size", 135.0),
            gap: part("gap", 40.0),
            ink: match id.text(SECTION, "ink") {
                "mark" => "mark",
                "own" => "own",
                _ => "text",
            },
            color: id.text(SECTION, "color").to_string(),
            disc: id.flag(SECTION, "disc"),
            disc_color: id.text(SECTION, "discColor").to_string(),
            repeat: id.num(SECTION, "repeat").unwrap_or(0.0),
        }))
    }

    /// The room of an icon beside a text, in parts of the text's size.
    fn room(&self) -> f64 {
        self.size + self.gap
    }

    /// The letters an icon beside a name takes.
    fn letters(&self) -> usize {
        (self.room() / EM - 1e-9).ceil().clamp(2.0, 20.0) as usize
    }
}

/// A value of the drawing: its icon, and the one its figure gives it.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    name: String,
    icon: Option<Drawn>,
    rule: Option<Drawn>,
}

/// The values of one drawing with their icons.
#[derive(Debug, Clone)]
pub(crate) struct Table {
    icons: Arc<Icons>,
    entries: Vec<Entry>,
    at: HashMap<String, usize>,
}

/// What a row of the data has: its names (the first its category) and its figure with the target it is
/// measured against.
pub(crate) struct Given {
    pub names: Vec<String>,
    pub figure: Option<f64>,
    pub target: Option<f64>,
}

impl Table {
    /// The icons of `k` for the `rows` of a drawing; `None` without one.
    pub(crate) fn of(k: &Look, rows: impl Iterator<Item = Given>) -> Option<Table> {
        let icons = k.icons.clone()?;
        let mut t = Table {
            icons,
            entries: Vec::new(),
            at: HashMap::new(),
        };
        // the figure of a value drawn by several rows is none of theirs: it has no icon by a rule
        let mut figures: Vec<Option<(f64, Option<f64>)>> = Vec::new();
        let mut rows_of: Vec<usize> = Vec::new();
        for r in rows {
            for name in &r.names {
                let key = key_of(name);
                if key.is_empty() {
                    continue;
                }
                let i = match t.at.get(&key) {
                    Some(i) => *i,
                    None => {
                        if t.entries.len() >= MAX_SEEN {
                            continue;
                        }
                        // (a date is a point of an axis, not a value with a name)
                        let other = || {
                            t.icons
                                .others
                                .clone()
                                .filter(|_| crate::spec::parse_iso(name).is_none())
                        };
                        t.entries.push(Entry {
                            name: name.clone(),
                            icon: t.icons.of.get(&key).cloned().or_else(other),
                            rule: None,
                        });
                        figures.push(None);
                        rows_of.push(0);
                        t.at.insert(key, t.entries.len() - 1);
                        t.entries.len() - 1
                    }
                };
                if let Some(c) = rows_of.get_mut(i) {
                    *c += 1;
                }
                if let Some(f) = figures.get_mut(i) {
                    *f = r.figure.map(|v| (v, r.target));
                }
            }
        }
        for ((e, f), n) in t.entries.iter_mut().zip(figures).zip(rows_of) {
            if let (Some((v, target)), 1) = (f, n) {
                let l = &t.icons.rules;
                e.rule = l.iter().find(|r| r.test.holds(v, target)).map(|r| r.icon.clone());
            }
        }
        Some(t)
    }

    /// One icon for so many (0: no pictogram).
    pub(crate) fn repeat(&self) -> f64 {
        self.icons.repeat
    }

    /// Whether the drawing `with` tags holds the names of the one `without`: as many, and as many whole.
    pub(crate) fn keeps_names(&self, with: &[Prim], without: &[Prim]) -> bool {
        let (a, b) = (self.named(with), self.named(without));
        a.0 >= b.0 && a.1 >= b.1
    }

    /// How many names of values with an icon beside them the drawing `prims` holds, and how many are whole:
    /// tagged in one, by their letters in the one laid out without a tag.
    fn named(&self, prims: &[Prim]) -> (usize, usize) {
        let whole = |s: &str| -> Option<bool> {
            if s.contains(TAG) {
                let (i, before, after) = parted(s);
                let (after, tail) = tailed(after);
                // (one cut for its icon alone takes its room back)
                let name = i
                    .and_then(|i| self.entries.get(i))
                    .map_or(0, |e| width_units(&e.name));
                let all = width_units(before) + name + width_units(tail);
                return Some(!after.ends_with('…') || all <= width_units(s));
            }
            // (a legend may write the figure after the name)
            let short = tailed(s).0;
            if let Some(i) = [s, short].into_iter().find_map(|s| self.at.get(&key_of(s))) {
                let e = self.entries.get(*i)?;
                return (!self.tag(&e.name).is_empty()).then_some(true);
            }
            let start = key_of(short.strip_suffix('…')?);
            let is = |e: &Entry| key_of(&e.name).starts_with(&start) && !self.tag(&e.name).is_empty();
            (!start.is_empty() && self.entries.iter().any(is)).then_some(false)
        };
        let l = prims.iter().filter_map(|p| match p {
            Prim::Text { text, .. } => whole(text),
            _ => None,
        });
        l.fold((0, 0), |a, w| (a.0 + 1, a.1 + usize::from(w)))
    }

    fn beside(&self) -> bool {
        !matches!(self.icons.place, Place::Figure | Place::Inside)
    }

    /// What the label of value `name` starts with; "" for one without an icon beside it.
    pub(crate) fn tag(&self, name: &str) -> String {
        let Some((i, e)) = self
            .at
            .get(&key_of(name))
            .and_then(|i| Some((*i, self.entries.get(*i)?)))
        else {
            return String::new();
        };
        let n = usize::from(e.icon.is_some() && self.beside()) + usize::from(e.rule.is_some());
        let Some(at) = u32::try_from(i)
            .ok()
            .and_then(|i| char::from_u32(FIRST + i))
            .filter(|_| n > 0)
        else {
            return String::new();
        };
        let mut s = String::from(TAG);
        s.push(at);
        s.extend(std::iter::repeat_n(FILL, n * self.icons.letters() - 2));
        s
    }

    /// The tags of its values.
    pub(crate) fn tags(&self) -> Tags {
        let instead = self.icons.place == Place::Instead;
        let of = |(key, i): (&String, &usize)| {
            let e = self.entries.get(*i)?;
            let tag = self.tag(&e.name);
            (!tag.is_empty()).then(|| (key.clone(), (tag, instead && e.icon.is_some())))
        };
        Tags(self.at.iter().filter_map(of).collect())
    }

    /// The tags as a layout's input takes them (`$icons`).
    pub(crate) fn json(&self) -> Value {
        let tags = self.tags().0.into_iter();
        Value::Object(tags.map(|(k, (tag, alone))| (k, json!([tag, alone]))).collect())
    }
}

/// `label`, that of the text `name`, with the tag the input's `$icons` holds for it.
pub(crate) fn tagged(input: &Value, name: &str, label: String) -> String {
    let Some(l) = input.get("$icons").and_then(|m| m.get(key_of(name))) else {
        return label;
    };
    let tag = l.get(0).and_then(Value::as_str).unwrap_or("");
    joined(tag, l.get(1) == Some(&Value::Bool(true)), label)
}

/// `label` after `tag`; `alone`, the tag in its place.
fn joined(tag: &str, alone: bool, label: String) -> String {
    if tag.is_empty() {
        label
    } else if alone {
        tag.to_string()
    } else {
        format!("{tag}{label}")
    }
}

/// The tag of each value by its key, and whether it stands in the place of the name.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tags(HashMap<String, (String, bool)>);

impl Tags {
    /// `label`, that of value `name`, with its tag.
    pub(crate) fn on(&self, name: &str, label: String) -> String {
        match self.0.get(&key_of(name)) {
            Some((tag, alone)) => joined(tag, *alone, label),
            None => label,
        }
    }
}

/// `s` without its tag.
pub(crate) fn bare(s: &str) -> String {
    let (_, before, after) = parted(s);
    format!("{before}{after}")
}

/// The value a tagged text names, what is written before its tag (a figure), and after it.
fn parted(s: &str) -> (Option<usize>, &str, &str) {
    let Some((before, tagged)) = s.split_once(TAG) else {
        return (None, "", s);
    };
    let mut c = tagged.chars();
    let i = c.next().and_then(|c| u32::from(c).checked_sub(FIRST));
    (
        i.and_then(|i| usize::try_from(i).ok()),
        before,
        c.as_str().trim_start_matches(FILL),
    )
}

/// A name and what a legend writes after it, two spaces further (its figure).
fn tailed(s: &str) -> (&str, &str) {
    s.find("  ").map_or((s, ""), |i| s.split_at(i))
}

/// Takes the tags out of a layout's hits.
pub(crate) fn untag(v: &mut Value) {
    match v {
        Value::String(s) if s.contains(TAG) => *s = bare(s),
        Value::Array(l) => l.iter_mut().for_each(untag),
        Value::Object(m) => m.values_mut().for_each(untag),
        _ => {}
    }
}

/// The width of a text as fonts draw it, in parts of its size: nearer to it than [`width_units`], so that
/// an icon stands close to its name.
fn snug(s: &str) -> f64 {
    s.chars()
        .map(|c| match c {
            'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.27,
            'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '-' | '/' | ' ' | '"' => 0.36,
            'm' | 'w' | 'M' | 'W' | '%' | '@' => 0.87,
            '0'..='9' => 0.56,
            'A'..='Z' => 0.66,
            c if width_units(c.encode_utf8(&mut [0; 4])) > 1 => 1.0,
            _ => 0.54,
        })
        .sum()
}

type Box4 = [f64; 4];

fn meet(a: &Box4, b: &Box4) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// The way a text is read, for one level or upright.
fn way(rotate: f64) -> Option<(f64, f64)> {
    match rotate {
        0.0 => Some((1.0, 0.0)),
        -90.0 => Some((0.0, -1.0)),
        90.0 => Some((0.0, 1.0)),
        _ => None,
    }
}

/// The width of text `p` as it is drawn.
fn wide_of(p: &Prim) -> f64 {
    let Prim::Text {
        text,
        size,
        weight,
        font,
        ..
    } = p
    else {
        return 0.0;
    };
    let em = em_of(&font.family, f64::from(*weight)) / EM;
    snug(text) * size * em + (width_units(text) as f64 * font.spacing).max(0.0)
}

/// The box of a text.
fn box_of(p: &Prim) -> Option<Box4> {
    let Prim::Text {
        x,
        y,
        text,
        size,
        anchor,
        rotate,
        ..
    } = p
    else {
        return None;
    };
    if text.is_empty() {
        return None;
    }
    let wide = wide_of(p);
    let from = match *anchor {
        "start" => 0.0,
        "end" => -wide,
        _ => -wide / 2.0,
    };
    let half = size / 2.0;
    Some(match way(*rotate) {
        Some((ux, 0.0)) if ux > 0.0 => [x + from, y - half, x + from + wide, y + half],
        Some((_, uy)) => {
            let (a, b) = (y + uy * from, y + uy * (from + wide));
            [x - half, a.min(b), x + half, a.max(b)]
        }
        // (a slanted one: all it may reach)
        None => [x - wide, y - wide, x + wide, y + wide],
    })
}

/// What a finished drawing is, for its icons.
pub(crate) struct Scene<'a> {
    pub w: f64,
    pub h: f64,
    /// The rows drawn: their marks, for the icons inside them and those in their colour.
    pub rows: &'a [Row],
    /// The primitives that stay as they are when the visual is read from right to left.
    pub kept: &'a mut Vec<Kept>,
}

/// An icon that waits for its place to be free.
struct Asked {
    icon: Drawn,
    at: Box4,
    /// The colour of the text it goes with, and of the mark of its value.
    ink: String,
    mark: String,
    /// The primitive it goes with: it turns and stays with it.
    with: usize,
    /// The text of `with` when the icon has no room, and its box.
    back: Option<(Prim, Box4)>,
}

/// Takes the tags out of the drawing `prims` of look `k` and draws the icons of `table`.
pub(crate) fn put(prims: &mut Vec<Prim>, k: &Look, table: &Table, scene: Scene<'_>) {
    let icons = &table.icons;
    let marks = marks_of(prims, scene.rows, table);
    let mut asked: Vec<Asked> = Vec::new();
    // the names that keep no room for theirs
    let mut cut = 0;
    let capitals = k.id.as_ref().is_some_and(|id| id.flag("names", "capitals"));
    for (i, p) in prims.iter_mut().enumerate() {
        cut += usize::from(beside(p, i, table, &marks, capitals, &mut asked));
    }
    match icons.place {
        Place::Figure => over_figures(prims, k, table, &scene, &marks, &mut asked),
        Place::Inside => inside_marks(prims, k, table, &scene, &marks, &mut asked),
        _ => {}
    }
    asked.truncate(MAX_ICONS);
    let texts: Vec<(usize, Box4)> = prims
        .iter()
        .enumerate()
        .filter_map(|(i, p)| Some((i, box_of(p)?)))
        .collect();
    let few = asked.len().saturating_mul(prims.len().max(asked.len())) <= MAX_PAIRS;
    // all of one size: smaller together where the lines are too close for them
    let mut best: (Vec<Option<Box4>>, usize) = (Vec::new(), 0);
    for part in SMALLER {
        let l = placed(&asked, part, &texts, (scene.w, scene.h), few);
        let n = l.iter().flatten().count();
        if n > best.1 || best.0.is_empty() {
            best = (l, n);
        }
        if best.1 == asked.len() {
            break;
        }
    }
    // a few icons among names that have none would look like a choice
    let lonely = table.beside() && best.1 * 3 < (asked.len() + cut) * 2;
    let mut out: Vec<(Prim, Option<Prim>, usize)> = Vec::new();
    for (a, at) in asked.into_iter().zip(best.0) {
        match at.filter(|_| !lonely) {
            Some(at) => out.push(drawn(prims, k, icons, &a, at)),
            // the text takes back the room of its icon
            None => {
                if let (Some((text, _)), Some(p)) = (a.back, prims.get_mut(a.with)) {
                    *p = text;
                }
            }
        }
    }
    let kept = scene.kept;
    for (icon, disc, with) in out {
        let stays = kept.iter().find(|k| (k.from..k.to).contains(&with)).copied();
        for p in disc.into_iter().chain([icon]) {
            if let Some(k) = stays {
                kept.push(Kept {
                    from: prims.len(),
                    to: prims.len() + 1,
                    cx: k.cx,
                });
            }
            prims.push(p);
        }
    }
}

/// Where each icon of `asked` stands, `part` of its size; none without a free place, nor for the other icon of
/// its text.
fn placed(
    asked: &[Asked],
    part: f64,
    texts: &[(usize, Box4)],
    (w, h): (f64, f64),
    few: bool,
) -> Vec<Option<Box4>> {
    // a text that gets its room back may stand where another's icon was: that one goes too
    let mut lost: HashSet<usize> = HashSet::new();
    loop {
        let mut taken: Vec<Box4> = Vec::new();
        let mut out: Vec<Option<Box4>> = Vec::new();
        let before = lost.len();
        for a in asked {
            let b = grown(a, part);
            let at = [b[0] + 0.5, b[1] + 0.5, b[2] - 0.5, b[3] - 0.5].map(r2);
            let free = few
                && !lost.contains(&a.with)
                && at[2] - at[0] >= LEAST
                && b[0] >= 0.0
                && b[1] >= 0.0
                && b[2] <= w
                && b[3] <= h
                && !texts.iter().any(|(i, t)| *i != a.with && meet(&b, t))
                && !taken.iter().any(|t| meet(&b, t));
            if free {
                taken.push(b);
            } else {
                lost.insert(a.with);
            }
            out.push(free.then_some(at));
        }
        for (a, o) in asked.iter().zip(&out) {
            let over = |o: &Asked| {
                lost.contains(&o.with)
                    && o.back
                        .as_ref()
                        .is_some_and(|(_, t)| o.with != a.with && meet(&grown(a, part), t))
            };
            if o.is_some() && few && asked.iter().any(over) {
                lost.insert(a.with);
            }
        }
        if lost.len() == before {
            return out;
        }
    }
}

/// The box of icon `a` at `part` of its size, half a pixel larger.
fn grown(a: &Asked, part: f64) -> Box4 {
    let by = (a.at[2] - a.at[0]) * (1.0 - part) / 2.0 - 0.5;
    [a.at[0] + by, a.at[1] + by, a.at[2] - by, a.at[3] - by]
}

/// The colour of each value's mark, and the marks of the rows of its first.
fn marks_of(prims: &[Prim], rows: &[Row], table: &Table) -> HashMap<usize, String> {
    let mut out = HashMap::new();
    for r in rows {
        let Some(c) = r.prims.iter().find_map(|i| filled(prims.get(*i)?)) else {
            continue;
        };
        for n in &r.names {
            if let Some(i) = table.at.get(&key_of(n)) {
                out.entry(*i).or_insert_with(|| c.to_string());
            }
        }
    }
    out
}

/// The colour of a mark that is seen (a pattern's is its ink, a gradient's its first).
fn filled(p: &Prim) -> Option<&str> {
    match p {
        Prim::Rect {
            fill, opacity, deco, ..
        }
        | Prim::Circle {
            fill, opacity, deco, ..
        }
        | Prim::Poly {
            fill, opacity, deco, ..
        } if *opacity > 0.0 && !matches!(deco.mark, Mark::None | Mark::Under | Mark::Plate | Mark::Flow) => {
            let pat = deco.worn.as_ref().and_then(|w| w.pat.as_ref());
            Some(match pat {
                Some(p) => &p.ink,
                None if !deco.grad.is_empty() => &deco.grad,
                None => fill,
            })
        }
        _ => None,
    }
}

/// Takes the tag out of the text `p` and asks for the icons of its value beside it; whether its name had no
/// room for them.
fn beside(
    p: &mut Prim,
    i: usize,
    table: &Table,
    marks: &HashMap<usize, String>,
    capitals: bool,
    asked: &mut Vec<Asked>,
) -> bool {
    let icons = &table.icons;
    let (x0, y0, units) = match p {
        Prim::Text { x, y, text, .. } if text.contains(TAG) => (*x, *y, width_units(text)),
        _ => return false,
    };
    let (value, lead_text, rest) = match p {
        Prim::Text { text, .. } => {
            let (v, before, after) = parted(text);
            (
                v,
                before.to_string(),
                format!("{before}{after}").trim().to_string(),
            )
        }
        _ => return false,
    };
    let entry = value.and_then(|v| table.entries.get(v));
    let instead = icons.place == Place::Instead;
    let Prim::Text {
        text,
        size,
        fill,
        anchor,
        rotate,
        ..
    } = p
    else {
        return false;
    };
    let (size, anchor, rotate, ink) = (*size, *anchor, *rotate, fill.clone());
    text.clone_from(&rest);
    let Some(e) = entry else { return false };
    // the name as it is without an icon, in the room it had
    let whole = lead_text
        + &if capitals {
            e.name.to_uppercase()
        } else {
            e.name.clone()
        };
    let (named, tail) = tailed(&rest);
    let short = clip_to(&whole, units.saturating_sub(width_units(tail)));
    let plain = format!("{short}{tail}");
    let cut = named.ends_with('…');
    let letters = named.chars().count();
    if cut && (short == whole || letters < 4) {
        // the whole name goes before its icon does
        *text = plain;
        return true;
    }
    if instead || cut {
        *text = plain;
    }
    let back = box_of(p).map(|b| (p.clone(), b));
    let Some((ux, uy)) = way(rotate) else {
        return true;
    };
    if let Prim::Text { text, .. } = p {
        text.clone_from(&rest);
    }
    let first = e.icon.clone().filter(|_| table.beside());
    let (side, step) = (icons.size * size, icons.room() * size);
    let wide = wide_of(p);
    let (mut before, mut after): (Vec<Drawn>, Vec<Drawn>) = (Vec::new(), Vec::new());
    match (icons.place, first) {
        (Place::After, Some(d)) => after.push(d),
        (_, Some(d)) => before.push(d),
        _ => {}
    }
    if let Some(d) = e.rule.clone() {
        if icons.place == Place::After {
            before.push(d)
        } else {
            after.push(d)
        }
    }
    let n = (before.len() + after.len()) as f64;
    let alone = instead && rest.is_empty();
    // (an icon in the place of a name has no text to stand off from)
    let total = if alone {
        n * step - icons.gap * size
    } else {
        wide + n * step
    };
    let from = match anchor {
        "start" => 0.0,
        "end" => -total,
        _ => -total / 2.0,
    };
    let lead = before.len() as f64 * step;
    let tail = from + lead + if alone { 0.0 } else { wide + icons.gap * size };
    if let Prim::Text { x, y, .. } = p {
        let d = from
            + lead
            + match anchor {
                "start" => 0.0,
                "end" => wide,
                _ => wide / 2.0,
            };
        (*x, *y) = (r2(x0 + ux * d), r2(y0 + uy * d));
    }
    let ats = before
        .into_iter()
        .enumerate()
        .map(|(j, d)| (d, from + j as f64 * step))
        .chain(
            after
                .into_iter()
                .enumerate()
                .map(|(j, d)| (d, tail + j as f64 * step)),
        );
    for (icon, along) in ats {
        let (cx, cy) = (x0 + ux * (along + side / 2.0), y0 + uy * (along + side / 2.0));
        let half = side / 2.0;
        asked.push(Asked {
            icon,
            at: [cx - half, cy - half, cx + half, cy + half].map(r2),
            ink: ink.clone(),
            mark: value.and_then(|v| marks.get(&v)).cloned().unwrap_or_default(),
            with: i,
            back: back.clone(),
        });
    }
    false
}

/// The value of row `r` with an icon, the first of its names that has one of its own.
fn value_of(r: &Row, table: &Table) -> Option<usize> {
    let mut any = None;
    for n in &r.names {
        let Some(i) = table.at.get(&key_of(n)).copied() else {
            continue;
        };
        if table.icons.of.contains_key(&key_of(n)) {
            return Some(i);
        }
        if table.entries.get(i).is_some_and(|e| e.icon.is_some()) {
            any = any.or(Some(i));
        }
    }
    any
}

/// Whether what is under mark `p` does not show through it.
fn opaque(p: &Prim) -> bool {
    match p {
        Prim::Rect { opacity, .. } | Prim::Circle { opacity, .. } | Prim::Poly { opacity, .. } => {
            *opacity >= 0.3
        }
        _ => false,
    }
}

/// The box of a mark.
fn span(p: &Prim) -> Option<Box4> {
    match p {
        Prim::Rect { x, y, w, h, .. } => Some([*x, *y, x + w, y + h]),
        Prim::Circle { cx, cy, r, .. } => Some([cx - r, cy - r, cx + r, cy + r]),
        Prim::Poly { points, .. } => points.iter().fold(None, |b: Option<Box4>, (x, y)| {
            Some(b.map_or([*x, *y, *x, *y], |b| {
                [b[0].min(*x), b[1].min(*y), b[2].max(*x), b[3].max(*y)]
            }))
        }),
        _ => None,
    }
}

/// Asks for each row's icon over its figure, or after one written beside a level bar.
fn over_figures(
    prims: &[Prim],
    k: &Look,
    table: &Table,
    scene: &Scene<'_>,
    marks: &HashMap<usize, String>,
    asked: &mut Vec<Asked>,
) {
    let icons = &table.icons;
    let figures: Vec<(usize, Box4)> = prims
        .iter()
        .enumerate()
        .filter(|(_, p)| p.mark() == Mark::Value)
        .filter_map(|(i, p)| Some((i, box_of(p)?)))
        .collect();
    if figures.len().saturating_mul(scene.rows.len()) > MAX_PAIRS {
        return;
    }
    let mut taken: Vec<usize> = Vec::new();
    for r in scene.rows {
        let Some((v, icon)) = value_of(r, table).and_then(|v| Some((v, table.entries.get(v)?.icon.clone()?)))
        else {
            continue;
        };
        let bar = r.prims.iter().find_map(|i| {
            let p = prims.get(*i)?;
            filled(p)?;
            Some((p, span(p)?))
        });
        let Some((p, b)) = bar else { continue };
        let level = matches!(p.mark(), Mark::Bar("l" | "r"));
        let (mx, my) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
        // the figure in line with the mark, the nearest to it
        let near = figures
            .iter()
            .filter(|(i, _)| !taken.contains(i))
            .filter(|(_, f)| {
                let (fx, fy) = ((f[0] + f[2]) / 2.0, (f[1] + f[3]) / 2.0);
                if level {
                    (fy - my).abs() <= 2.0
                } else {
                    (fx - mx).abs() <= 2.0
                }
            })
            .map(|(i, f)| {
                let gap = if level {
                    (f[0] - b[2]).max(b[0] - f[2]).max(0.0)
                } else {
                    (f[1] - b[3]).max(b[1] - f[3]).max(0.0)
                };
                (gap, *i, *f)
            })
            .filter(|(gap, ..)| *gap <= 16.0)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let Some((_, i, f)) = near else { continue };
        taken.push(i);
        let Some(Prim::Text { size, fill, .. }) = prims.get(i) else {
            continue;
        };
        let (side, gap) = (icons.size * size, icons.gap * size);
        let at = if level {
            let y = (f[1] + f[3] - side) / 2.0;
            [f[2] + gap, y, f[2] + gap + side, y + side]
        } else {
            let x = (f[0] + f[2] - side) / 2.0;
            let y = f[1] - gap / 2.0 - side;
            [x, y, x + side, y + side]
        };
        asked.push(Asked {
            icon,
            at: at.map(r2),
            ink: if fill.is_empty() {
                k.label.to_string()
            } else {
                fill.clone()
            },
            mark: marks.get(&v).cloned().unwrap_or_default(),
            with: i,
            back: None,
        });
    }
}

/// Whether (`x`, `y`) is inside the outline `points`.
fn within(points: &[(f64, f64)], x: f64, y: f64) -> bool {
    let mut on = false;
    let last = points.last().copied();
    let mut before = last;
    for &(bx, by) in points {
        if let Some((ax, ay)) = before
            && (ay > y) != (by > y)
            && x < (bx - ax) * (y - ay) / (by - ay) + ax
        {
            on = !on;
        }
        before = Some((bx, by));
    }
    on
}

/// The box of a mark without its slanted end.
fn straight(p: &Prim) -> Option<Box4> {
    let mut s = span(p)?;
    if let Prim::Rect { deco, .. } = p {
        let slant = deco.worn.as_ref().map_or(0.0, |w| w.slant);
        match deco.sq {
            _ if slant <= 0.0 => {}
            "b" => s[1] += slant,
            "t" => s[3] -= slant,
            "l" => s[2] -= slant,
            _ => s[0] += slant,
        }
    }
    Some(s)
}

/// Whether the mark `p` holds the box `b`.
fn holds(p: &Prim, b: &Box4) -> bool {
    match p {
        Prim::Circle { cx, cy, r, .. } => {
            let dx = (b[0] - cx).abs().max((b[2] - cx).abs());
            let dy = (b[1] - cy).abs().max((b[3] - cy).abs());
            dx * dx + dy * dy <= r * r
        }
        Prim::Poly { points, .. } => {
            let mid = (b[0] + b[2]) / 2.0;
            let half = (b[1] + b[3]) / 2.0;
            let at = [
                (b[0], b[1]),
                (b[2], b[1]),
                (b[0], b[3]),
                (b[2], b[3]),
                (mid, b[1]),
                (mid, b[3]),
                (b[0], half),
                (b[2], half),
            ];
            at.iter().all(|(x, y)| within(points, *x, *y))
                && !points
                    .iter()
                    .any(|(x, y)| *x > b[0] && *x < b[2] && *y > b[1] && *y < b[3])
        }
        _ => straight(p).is_some_and(|s| b[0] >= s[0] && b[1] >= s[1] && b[2] <= s[2] && b[3] <= s[3]),
    }
}

/// The steps of the search for a place inside a mark, along each side.
const STEPS: usize = 12;

/// Asks for each row's icon inside its mark, nearest to its middle where no text is.
fn inside_marks(
    prims: &[Prim],
    k: &Look,
    table: &Table,
    scene: &Scene<'_>,
    marks: &HashMap<usize, String>,
    asked: &mut Vec<Asked>,
) {
    let side = r2(table.icons.size * k.name);
    let texts: Vec<Box4> = prims.iter().filter_map(box_of).collect();
    if texts.len().saturating_mul(scene.rows.len()) > MAX_PAIRS / 100 || side < LEAST {
        return;
    }
    for r in scene.rows {
        let Some((v, icon)) = value_of(r, table).and_then(|v| Some((v, table.entries.get(v)?.icon.clone()?)))
        else {
            continue;
        };
        let mark = r.prims.iter().find_map(|i| {
            let p = prims.get(*i)?;
            // (not a pale one, whose icons are drawn already)
            filled(p).filter(|_| opaque(p))?;
            Some((*i, p, span(p)?))
        });
        let Some((i, p, b)) = mark else { continue };
        let mid = match p {
            Prim::Poly { points, .. } => {
                let n = points.len().max(1) as f64;
                let (x, y) = points.iter().fold((0.0, 0.0), |a, q| (a.0 + q.0, a.1 + q.1));
                (x / n, y / n)
            }
            _ => ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0),
        };
        let at = |cx: f64, cy: f64| {
            let (x, y) = (r2(cx - side / 2.0), r2(cy - side / 2.0));
            [x, y, r2(x + side), r2(y + side)]
        };
        // (two pixels of the mark round the icon)
        let fits = |a: &Box4| {
            let round = [a[0] - 2.0, a[1] - 2.0, a[2] + 2.0, a[3] + 2.0];
            holds(p, &round) && !texts.iter().any(|t| meet(&round, t))
        };
        let mut best: Option<(f64, Box4)> = None;
        let first = at(mid.0, mid.1);
        if fits(&first) {
            best = Some((0.0, first));
        } else if b[2] - b[0] > side && b[3] - b[1] > side {
            for ix in 0..=STEPS {
                for iy in 0..=STEPS {
                    let part = |i: usize| i as f64 / STEPS as f64;
                    let cx = b[0] + side / 2.0 + (b[2] - b[0] - side) * part(ix);
                    let cy = b[1] + side / 2.0 + (b[3] - b[1] - side) * part(iy);
                    let far = r2((cx - mid.0) * (cx - mid.0) + (cy - mid.1) * (cy - mid.1));
                    if best.is_some_and(|(d, _)| d <= far) {
                        continue;
                    }
                    let a = at(cx, cy);
                    if fits(&a) {
                        best = Some((far, a));
                    }
                }
            }
        }
        let Some((_, at)) = best else { continue };
        asked.push(Asked {
            icon,
            at,
            ink: String::new(),
            mark: marks.get(&v).cloned().unwrap_or_default(),
            with: i,
            back: None,
        });
    }
}

/// The colours under the point (`x`, `y`): one, or the two of a pattern.
fn ground_at(prims: &[Prim], k: &Look, x: f64, y: f64) -> (String, Option<String>) {
    for p in prims.iter().rev() {
        let (fill, opacity, deco) = match p {
            Prim::Rect {
                fill, opacity, deco, ..
            }
            | Prim::Circle {
                fill, opacity, deco, ..
            }
            | Prim::Poly {
                fill, opacity, deco, ..
            } => (fill, *opacity, deco),
            _ => continue,
        };
        let point = [x, y, x, y];
        if opacity < 0.5 || deco.mark == Mark::Under || !holds(p, &point) {
            continue;
        }
        if let Some(pat) = deco.worn.as_ref().and_then(|w| w.pat.as_ref()) {
            let back = if pat.back.is_empty() {
                &k.surface
            } else {
                &pat.back
            };
            return (pat.ink.clone(), Some(back.clone()));
        }
        if !deco.grad.is_empty() {
            return (fill.clone(), Some(deco.grad.clone()));
        }
        return (fill.clone(), None);
    }
    (k.surface.clone(), None)
}

/// An image of one's own in the square `[x, y, side]`, in its own colours.
fn pictured(pic: &Pic, [x, y, side]: [f64; 3], back: &str) -> Prim {
    let mut p = crate::chart_pack::rect(r2(x), r2(y), side, side, back, 1.0);
    if let Prim::Rect { deco, .. } = &mut p {
        deco.role = "icon";
        deco.worn.get_or_insert_default().pic = Some(Box::new(pic.clone()));
    }
    p
}

/// The icon `a`, and the disc it stands on.
fn drawn(prims: &[Prim], k: &Look, icons: &Icons, a: &Asked, at: Box4) -> (Prim, Option<Prim>, usize) {
    let (cx, cy) = ((at[0] + at[2]) / 2.0, (at[1] + at[3]) / 2.0);
    let side = r2(at[2] - at[0]);
    let (ground, other) = ground_at(prims, k, cx, cy);
    let best = k.on(&ground, other.as_deref().unwrap_or(&ground));
    let wanted = match icons.ink {
        // (the colour chosen for a value is its own)
        _ if !a.icon.color.is_empty() => a.icon.color.as_str(),
        "mark" if !a.mark.is_empty() => &a.mark,
        "own" if !icons.color.is_empty() => &icons.color,
        // (inside a mark, the ink that reads best on it, as a text there)
        _ if a.ink.is_empty() => &best,
        _ => &a.ink,
    };
    let reads = |c: &str, on: &str| contrast(c, on) >= 3.0;
    // over a pattern or on demand it has a disc: its own colour, or a pale one of the icon's
    let patterned = other.as_ref().is_some_and(|o| contrast(&ground, o) > 1.5);
    let disc = (icons.disc || patterned).then(|| {
        if !icons.disc_color.is_empty() {
            icons.disc_color.clone()
        } else if patterned || ground != k.surface {
            k.surface.clone()
        } else {
            crate::look::mix(&k.surface, wanted, 0.16)
        }
    });
    let on = disc.as_deref().unwrap_or(&ground);
    let second = if disc.is_some() { None } else { other.as_deref() };
    let fits = |c: &str| reads(c, on) && second.is_none_or(|o| reads(c, o));
    let stroke = if fits(wanted) {
        wanted.to_string()
    } else if !a.ink.is_empty() && fits(&a.ink) {
        a.ink.clone()
    } else {
        k.on(on, second.unwrap_or(on))
    };
    let inner = if disc.is_some() { r2(side * 0.64) } else { side };
    let icon = if let Some(pic) = &a.icon.pic {
        pictured(pic, [cx - inner / 2.0, cy - inner / 2.0, inner], &k.surface)
    } else {
        Prim::Icon {
            x: r2(cx - inner / 2.0),
            y: r2(cy - inner / 2.0),
            side: inner,
            art: a.icon.art.clone(),
            stroke,
            cut: None,
        }
    };
    let disc = disc.map(|c| {
        let mut p = crate::chart_pack::circle(cx, cy, side / 2.0, &c, 1.0);
        if let Prim::Circle { deco, .. } = &mut p {
            deco.role = "disc";
        }
        p
    });
    (icon, disc, a.with)
}

/// The path of the drawing `d` at (`x`, `y`), its grid `scale` pixels a unit; `None` for what is no drawing
/// of ours.
pub(crate) fn path_of(d: &str, x: f32, y: f32, scale: f32) -> Option<tiny_skia::Path> {
    if d.len() > MAX_LIST {
        return None;
    }
    let mut b = tiny_skia::PathBuilder::new();
    let mut words = d.split(' ');
    let mut open = false;
    while let Some(w) = words.next() {
        let mut p = || -> Option<(f32, f32)> {
            let mut n = || {
                words
                    .next()?
                    .parse::<f32>()
                    .ok()
                    .filter(|n| (-2.0..=26.0).contains(n))
            };
            Some((x + n()? * scale, y + n()? * scale))
        };
        match w {
            "M" => {
                let (x, y) = p()?;
                b.move_to(x, y);
                open = true;
            }
            "L" if open => {
                let (x, y) = p()?;
                b.line_to(x, y);
            }
            "C" if open => {
                let ((x1, y1), (x2, y2), (x, y)) = (p()?, p()?, p()?);
                b.cubic_to(x1, y1, x2, y2, x, y);
            }
            "Z" if open => b.close(),
            _ => return None,
        }
    }
    b.finish()
}

/// Draws the icon `art` in a square at (`x`, `y`), of `side` pixels; the part `cut` says of it alone.
pub(crate) fn draw(
    cv: &mut Canvas,
    (x, y, side): (f32, f32, f32),
    art: &str,
    ink: Rgb,
    alpha: f32,
    cut: Option<(&'static str, f64)>,
) {
    let scale = side / GRID;
    let width = 2.0 * scale;
    if crate::canvas::high_contrast_on()
        && let Some(p) = path_of(art, x, y, scale).filter(|_| cut.is_none())
    {
        // it reads over a filled or hatched mark
        cv.stroke_round(&p, Rgb::WHITE, alpha, 3.0 * width, None);
    }
    let Some((from, part)) = cut else {
        if let Some(p) = path_of(art, x, y, scale) {
            cv.stroke_round(&p, ink, alpha, width, None);
        }
        return;
    };
    let long = side * part as f32;
    let (dx, dy, w, h) = match from {
        "b" => (0.0, side - long, side, long),
        "t" => (0.0, 0.0, side, long),
        "l" => (0.0, 0.0, long, side),
        _ => (side - long, 0.0, long, side),
    };
    if let Some(mut inner) = cv.layer(x + dx, y + dy, w.max(0.5), h.max(0.5)) {
        if let Some(p) = path_of(art, -dx, -dy, scale) {
            inner.stroke_round(&p, ink, alpha, width, None);
        }
        cv.draw(&inner, x + dx, y + dy, 1.0);
    }
}

/// The side of the grid icons are drawn on.
const GRID: f32 = 24.0;

/// Draws bars as rows of their value's icon, one for so many: each bar grows pale and its icons fill it up
/// to its value, the last one cut there. Whether it did: only where every bar is as long as its figure says,
/// from one baseline, and an icon has the room to be seen.
/// `under`: how dark what shows through the bar may be, in parts of its colour.
pub(crate) fn repeat(
    prims: &mut Vec<Prim>,
    k: &Look,
    table: &Table,
    rows: &[Row],
    under: f64,
    figure: &dyn Fn(usize) -> Option<f64>,
) -> bool {
    let each = table.icons.repeat;
    if each <= 0.0 {
        return false;
    }
    // (the row's icon, its bar, its length and figure)
    let mut bars: Vec<(Drawn, usize, f64, f64)> = Vec::new();
    for r in rows {
        let mut seen = r.prims.iter().filter(|i| {
            prims
                .get(**i)
                .is_some_and(|p| matches!(p.mark(), Mark::Bar(_)) && filled(p).is_some())
        });
        let Some(&i) = seen.next() else { continue };
        let Some(Prim::Rect { w, h, .. }) = prims.get(i) else {
            return false;
        };
        let long = match prims.get(i).map(Prim::mark) {
            Some(Mark::Bar("b" | "t")) => *h,
            Some(Mark::Bar("l" | "r")) => *w,
            _ => return false,
        };
        let (Some(v), None) = (figure(r.row), seen.next()) else {
            return false;
        };
        // (an image is not cut at a value: its bars stay bars)
        let icon = value_of(r, table).and_then(|v| table.entries.get(v)?.icon.clone());
        let Some(icon) = icon.filter(|i| i.pic.is_none()) else {
            return false;
        };
        bars.push((icon, i, long, v.abs()));
    }
    let Some(longest) = bars
        .iter()
        .max_by(|a, b| a.3.total_cmp(&b.3))
        .filter(|b| b.3 > 0.0)
    else {
        return false;
    };
    let one = longest.2 / longest.3;
    let step = one * each;
    let across = bars
        .iter()
        .filter_map(|b| match prims.get(b.1) {
            Some(Prim::Rect { w, h, deco, .. }) => Some(if matches!(deco.mark, Mark::Bar("b" | "t")) {
                *w
            } else {
                *h
            }),
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    let side = r2((step * 0.92).min(across));
    let count: f64 = bars.iter().map(|b| (b.3 / each).ceil()).sum();
    let true_to = |b: &(Drawn, usize, f64, f64)| (b.2 - b.3 * one).abs() <= 1.0;
    if side < LEAST || count > MAX_ICONS as f64 || !bars.iter().all(true_to) {
        return false;
    }
    let mut out = Vec::new();
    for (icon, i, long, v) in bars {
        let Some(p) = prims.get_mut(i) else { continue };
        let stroke = filled(p).unwrap_or("").to_string();
        let side_of = p.mark();
        let Prim::Rect {
            x,
            y,
            w,
            h,
            fill,
            opacity,
            deco,
        } = p
        else {
            continue;
        };
        if let Some(worn) = &mut deco.worn {
            worn.pat = None;
            worn.cast = None;
            // (the last icon ends at the value, not on a slope)
            worn.slant = 0.0;
        }
        deco.grad.clear();
        deco.stroke.clear();
        deco.shadow = 0.0;
        fill.clone_from(&stroke);
        *opacity = PALE;
        let ground = crate::look::mix(&k.surface, &stroke, PALE.max(under));
        let ink = if contrast(&stroke, &ground) >= 3.0 {
            stroke
        } else {
            k.label.to_string()
        };
        let b = [*x, *y, *x + *w, *y + *h];
        let pad = (step - side) / 2.0;
        let mut n = 0.0;
        while n * each < v - 1e-9 * v {
            let from = n * step + pad;
            // the part of the icon before the end of the bar
            let cut = ((long - from) / side).clamp(0.0, 1.0);
            n += 1.0;
            if cut < 0.05 {
                break;
            }
            let (cx, cy) = ((b[0] + b[2] - side) / 2.0, (b[1] + b[3] - side) / 2.0);
            let (x, y, way) = match side_of {
                Mark::Bar("b") => (cx, b[3] - from - side, "b"),
                Mark::Bar("t") => (cx, b[1] + from, "t"),
                Mark::Bar("l") => (b[0] + from, cy, "l"),
                _ => (b[2] - from - side, cy, "r"),
            };
            out.push(Prim::Icon {
                x: r2(x),
                y: r2(y),
                side,
                art: icon.art.clone(),
                stroke: ink.clone(),
                cut: (cut < 1.0).then(|| (way, r2(cut))),
            });
        }
    }
    prims.extend(out);
    true
}

/// How much is left of a bar under its icons.
const PALE: f64 = 0.18;

#[cfg(test)]
#[path = "value_icons_tests.rs"]
mod tests;
