//! Events on a curve (docs/formats/chart-pack.md "Events"): what happened that day, on the chart. A text
//! measure gives them, one to a line, its fields apart by tabs (title, start, end, kind, detail, link; a
//! plain text is the title of an event at its row's own axis value), so that the filters and the roles of
//! the model decide which there are. Each is a thin vertical line under a small mark over the plot, one
//! with an end a band too; marks that would touch are one with their number. The Rust twin of
//! `crates/engine/src/chart_pack/events.ts`.
//!
//! Role: render visual

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::{MS_PER_DAY, cell_text, est, fit, line, opt_bool, options_of, poly, rect};
use crate::clear::Clear;
use crate::look::{Look, mix, text_w};
use crate::spec::{Prim, date_text, parse_iso};
use crate::visual_words;

/// The cell of the row that holds the events (`chart_pack::roles`).
pub(crate) const CELL: usize = 5;
/// Most events read; past them they are counted.
pub const MAX_EVENTS: usize = 1000;
/// Most events a mark's tooltip names.
pub const MAX_NAMED: usize = 10;
/// The height the marks take over the plot.
pub(crate) const STRIP: f64 = 20.0;
/// The size of a mark's number.
const COUNT: f64 = 10.0;

/// Where a row stands on the axis: its key on a date or number axis, else its category.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Place {
    Key(f64),
    Category(String),
}

/// An event as a row gives it.
struct Read {
    record: String,
    place: Place,
}

#[derive(Debug, Clone)]
struct Event {
    from: f64,
    to: Option<f64>,
    title: String,
    /// When, as its tooltip says it.
    when: String,
    kind: String,
    detail: String,
    link: String,
    /// Its parts as its table gives them, for who corrects it there.
    told: Value,
}

/// The events of a drawing, in the order of the axis.
#[derive(Default)]
pub(crate) struct Events {
    read: Vec<Read>,
    seen: HashSet<(String, String)>,
    /// Those past [`MAX_EVENTS`].
    more: usize,
    list: Vec<Event>,
}

fn field(record: &str, i: usize, most: usize) -> String {
    let t = record.split('\t').nth(i).unwrap_or("").trim();
    t.chars().take(most).collect()
}

/// The parts of an event as its table gives them, by the names `visual.edit_event` takes.
fn told(record: &str) -> Value {
    let keys = ["title", "date", "end", "kind", "detail", "link"];
    let parts = keys
        .iter()
        .enumerate()
        .map(|(i, k)| ((*k).to_string(), json!(field(record, i, 2000))));
    Value::Object(parts.collect())
}

/// A day, or a moment, as a tooltip writes it: in the axis's format when it has the day, else ISO.
fn moment(ms: f64, fmt: &str, lang: &str) -> String {
    let day = (ms / MS_PER_DAY).floor() * MS_PER_DAY;
    let own = if fmt.to_ascii_lowercase().contains('d') {
        crate::fmt::date_label(day, fmt, lang)
    } else {
        None
    };
    let mut s = own.unwrap_or_else(|| date_text(day, false));
    if ms - day >= 60_000.0 {
        s.push(' ');
        s.extend(date_text(ms, true).chars().skip(11));
    }
    s
}

impl Events {
    /// Reads the events of a row. Whether the row holds nothing else: it is no point of a line.
    pub(crate) fn read(&mut self, row: &[Value], place: Place) -> bool {
        // (a number put in the role is no event)
        let text = row.get(CELL).and_then(Value::as_str).unwrap_or("");
        if text.trim().is_empty() {
            return false;
        }
        let at = match &place {
            Place::Key(k) => k.to_bits().to_string(),
            Place::Category(c) => c.clone(),
        };
        for record in text
            .split('\n')
            .map(str::trim_end)
            .filter(|r| !r.trim().is_empty())
        {
            // (each series repeats the events of its axis value; one that has its date is the same on every row)
            let dated = matches!(place, Place::Key(_)) && parse_iso(&field(record, 1, 40)).is_some();
            let whose = if dated { String::new() } else { at.clone() };
            if self.seen.contains(&(record.to_string(), whose.clone())) {
                continue;
            }
            if self.read.len() >= MAX_EVENTS {
                self.more = self.more.saturating_add(1);
                continue;
            }
            self.seen.insert((record.to_string(), whose));
            self.read.push(Read {
                record: record.to_string(),
                place: place.clone(),
            });
        }
        row.get(2..CELL)
            .is_none_or(|l| l.iter().all(|c| cell_text(Some(c)).is_empty()))
    }

    /// Places the events on the axis: `keys` its values in order, `cats` the place of each category
    /// (`None`: a date or number axis), `time`: dates. Returns how many are past the limit, and how
    /// many stand at a value the lines do not have (none on an axis of dates).
    pub(crate) fn settle(
        &mut self,
        keys: &[f64],
        cats: Option<&HashMap<String, usize>>,
        time: bool,
        fmt: &str,
        lang: &str,
    ) -> (usize, usize) {
        let (Some(&lo), Some(&hi)) = (keys.first(), keys.last()) else {
            return (0, 0);
        };
        // the last date stands for the time up to where the next would be
        let mut gap = f64::INFINITY;
        for w in keys.windows(2) {
            if let [a, b] = w {
                gap = gap.min(b - a);
            }
        }
        if !gap.is_finite() {
            gap = MS_PER_DAY;
        }
        let mut outside = 0;
        // on an axis of names or numbers an event with an end is given at each value it lasts over
        let mut lasting: Vec<(Event, Vec<f64>)> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        for r in std::mem::take(&mut self.read) {
            let start = parse_iso(&field(&r.record, 1, 40));
            let end = parse_iso(&field(&r.record, 2, 40)).filter(|to| start.is_some_and(|from| *to > from));
            let key = match &r.place {
                Place::Key(k) => Some(*k),
                Place::Category(c) => cats.and_then(|m| m.get(c)).map(|i| *i as f64),
            };
            let kind = field(&r.record, 3, 100);
            let title = [field(&r.record, 0, 200), kind.clone()]
                .into_iter()
                .find(|t| !t.is_empty())
                .unwrap_or_else(|| visual_words::word(lang, "Event").to_string());
            let when = match start.or(key.filter(|_| time)) {
                Some(a) => match end {
                    Some(b) => format!("{} – {}", moment(a, fmt, lang), moment(b, fmt, lang)),
                    None => moment(a, fmt, lang),
                },
                None => String::new(),
            };
            let mut e = Event {
                from: 0.0,
                to: None,
                title,
                when,
                kind,
                detail: field(&r.record, 4, 500),
                link: field(&r.record, 5, 1000),
                told: told(&r.record),
            };
            if time {
                let from = start.or(key).unwrap_or(lo);
                // (one of another year than the lines show is not missing from them)
                if from >= hi + gap || end.unwrap_or(from) < lo {
                    continue;
                }
                e.from = from.max(lo).min(hi);
                e.to = end.map(|t| t.min(hi)).filter(|t| *t > e.from);
                self.list.push(e);
                continue;
            }
            let key = key.filter(|k| *k >= lo && *k <= hi);
            if end.is_none() {
                match key {
                    Some(k) => {
                        e.from = k;
                        self.list.push(e);
                    }
                    None => outside += 1,
                }
                continue;
            }
            let i = *at.entry(r.record).or_insert(lasting.len());
            if i == lasting.len() {
                lasting.push((e, Vec::new()));
            }
            if let Some((_, l)) = lasting.get_mut(i) {
                l.extend(key);
            }
        }
        // each run of neighbouring values is one band
        let place = |k: f64| keys.partition_point(|x| *x < k);
        for (e, mut l) in lasting {
            l.sort_by(f64::total_cmp);
            if l.is_empty() {
                outside += 1;
            }
            let mut runs: Vec<(f64, f64)> = Vec::new();
            for k in l {
                match runs.last_mut() {
                    Some(r) if place(k) <= place(r.1) + 1 => r.1 = k,
                    _ => runs.push((k, k)),
                }
            }
            for (from, to) in runs {
                self.list.push(Event {
                    from,
                    to: (to > from).then_some(to),
                    ..e.clone()
                });
            }
        }
        self.list.sort_by(|a, b| a.from.total_cmp(&b.from));
        (self.more, outside)
    }

    pub(crate) fn any(&self) -> bool {
        !self.list.is_empty()
    }

    /// Draws them, behind the lines of the plot `[x0, y0, x1, y1]`: the bands, then for each mark its
    /// line down to `y1` and the mark at the height `mid`, in the [`STRIP`] over the plot, its title
    /// beside it where there is room. Each mark becomes a hit in `hits` that says its tooltip; `clear`
    /// learns its line, as line `of`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw(
        &self,
        p: &mut Vec<Prim>,
        hits: &mut Vec<(i64, usize, Value)>,
        marked: &mut HashMap<usize, Value>,
        clear: &mut Clear,
        of: usize,
        (k, input, lang): (&Look, &Value, &str),
        sx: &dyn Fn(f64) -> f64,
        [x0, y0, x1, y1]: [f64; 4],
        mid: f64,
    ) {
        // bands that meet are one shade: a second over the first would darken it
        let mut shades: Vec<(f64, f64)> = Vec::new();
        for e in &self.list {
            let Some(to) = e.to else { continue };
            let (a, b) = (sx(e.from), sx(to));
            match shades.last_mut() {
                Some(s) if a <= s.1 => s.1 = s.1.max(b),
                _ => shades.push((a, b)),
            }
        }
        for (a, b) in shades {
            p.push(rect(a, y0, b - a, y1 - y0, &k.text, 0.1));
            p.push(line(b, y0, b, y1, &k.text, 0.75));
        }
        // (lighter than the marks, 3:1 or more)
        let thin = mix(&k.text, &k.surface, 0.3);
        // marks nearer than this are one
        let near = (est(&self.list.len().to_string(), COUNT) + 10.0).max(18.0);
        let mut marks: Vec<(f64, Vec<&Event>)> = Vec::new();
        for e in &self.list {
            let x = sx(e.from);
            match marks.last_mut() {
                Some((at, l)) if x - *at < near => {
                    l.push(e);
                    *at += (x - *at) / l.len() as f64;
                }
                _ => marks.push((x, vec![e])),
            }
        }
        let titles = opt_bool(options_of(input), "eventTitles", true);
        // the end of the last mark or title written
        let mut used = x0 - 4.0;
        for (i, (x, l)) in marks.iter().enumerate() {
            let x = *x;
            let half = if l.len() > 1 {
                (est(&l.len().to_string(), COUNT) / 2.0 + 4.0).max(7.0)
            } else {
                5.0
            };
            p.push(line(x, mid + 6.0, x, y1, &thin, 1.0));
            clear.line(of, &[(x, mid), (x, y1)]);
            clear.mark([x - half, mid - 7.0, x + half, mid + 7.0]);
            let mut said = json!({"events": l.len(), "tip": tip(l, lang)});
            if let [e] = l.as_slice()
                && is_web(&e.link)
            {
                said["link"] = json!(e.link);
            }
            hits.push((-1, p.len(), said));
            marked.insert(
                p.len(),
                l.iter().take(MAX_NAMED).map(|e| e.told.clone()).collect(),
            );
            if l.len() > 1 {
                let mut m = rect(x - half, mid - 7.0, 2.0 * half, 14.0, &k.text, 1.0);
                if let Prim::Rect { deco, .. } = &mut m {
                    deco.rx = 7.0;
                    deco.role = "pill";
                }
                p.push(m);
                p.push(text_w(
                    x,
                    mid,
                    l.len().to_string(),
                    COUNT,
                    &k.surface,
                    "middle",
                    0.0,
                    600,
                ));
                used = x + half;
                continue;
            }
            let d = [(x, mid - 6.0), (x + 5.0, mid), (x, mid + 6.0), (x - 5.0, mid)];
            p.push(poly(&d, &k.text, 1.0));
            let Some(e) = l.first().filter(|_| titles) else {
                used = x + half;
                continue;
            };
            // whole at its right, else whole at its left, else cut at its right
            let next = marks.get(i + 1).map_or(x1, |m| m.0 - near / 2.0 - 2.0);
            let (right, left) = (next - x - 9.0, x - 9.0 - used - 4.0);
            let wide = est(&e.title, k.tick);
            let at_left = wide > right && wide <= left;
            let s = if at_left {
                e.title.clone()
            } else if wide <= right || right >= 4.0 * k.tick {
                fit(&e.title, k.tick, right)
            } else {
                String::new()
            };
            used = if at_left || s.is_empty() {
                x + half
            } else {
                x + 9.0 + est(&s, k.tick)
            };
            if !s.is_empty() {
                let (tx, anchor) = if at_left {
                    (x - 9.0, "end")
                } else {
                    (x + 9.0, "start")
                };
                p.push(text_w(tx, mid, s, k.tick, &k.label, anchor, 0.0, 400));
            }
        }
    }
}

/// The events of a cell as a table in words says them: each its day and its title.
pub(crate) fn in_words(text: &str) -> String {
    let one = |r: &str| {
        let day = parse_iso(&field(r, 1, 40)).map(|d| date_text(d, false));
        let parts = [day.unwrap_or_default(), field(r, 0, 200)];
        parts.join(" ").trim().to_string()
    };
    let l: Vec<String> = text.lines().take(MAX_EVENTS).map(one).collect();
    l.join("; ")
}

/// Whether an event's link is a web address, which a click on its mark opens.
fn is_web(link: &str) -> bool {
    let l = link.to_ascii_lowercase();
    l.starts_with("https://") || l.starts_with("http://")
}

/// A mark's tooltip: an event's title, date, kind, detail and link; for several, their number, then the
/// date and the title of each.
fn tip(l: &[&Event], lang: &str) -> Vec<[String; 2]> {
    let w = |en: &'static str| visual_words::word(lang, en).to_string();
    if let [e] = l {
        return [
            ("Event", &e.title),
            ("Date", &e.when),
            ("Kind", &e.kind),
            ("Detail", &e.detail),
            ("Link", &e.link),
        ]
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(n, v)| [w(n), v.clone()])
        .collect();
    }
    let mut out = vec![[w("Events"), l.len().to_string()]];
    for e in l.iter().take(MAX_NAMED) {
        out.push([e.when.clone(), e.title.clone()]);
    }
    if let Some(more) = l.len().checked_sub(MAX_NAMED).filter(|n| *n > 0) {
        out.push([
            String::new(),
            visual_words::fill(lang, "and {0} more", &[&more.to_string()]),
        ]);
    }
    out
}
