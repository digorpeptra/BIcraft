//! What a reader may choose on a page, as a phone offers it ([`crate::phone_filters`]): its slicers and the
//! filter cards of the page and of the report, each with what is chosen now, in one list of plain values.
//!
//! Role: read filter report (ui)
//!
//! - **From the snapshot.** The values, their words and what is on are those the page draws
//!   (`bicraft_render::words::slicer_items`); a card's values are the Filters pane's (`column.values`).
//! - **As on a computer.** A card its author hid is not there, one they locked is only said, and a report
//!   that hides its Filters pane from readers gives its slicers alone. What has no choice here (a Top N, a
//!   condition on a measure or on a text) is said in words, and can be cleared.
//! - **To the engine.** A choice is an action of `view.interact` ([`Choice::action`]): the same ones a click
//!   on the slicer or on the card sends.

use bicraft_locale::calendar;
use bicraft_render::FontBook;
pub use bicraft_render::phone_page::day;
use bicraft_render::slicer_levels::Node;
use bicraft_render::visual_words;
use serde_json::{Value, json};

use crate::App;
use crate::filters_pane::{self, Card, same_value};
use crate::i18n::Lang;

/// Most values of a slicer or of a card kept here; past them its search asks the engine.
pub const MAX_ITEMS: usize = 1000;
/// Most choices of a page.
const MAX_CHOICES: usize = bicraft_render::phone_page::MAX_PILLS;
/// Most characters of a value in a pill.
const SHORT: usize = 24;

/// Where a choice is made.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Of {
    Slicer {
        page: String,
        visual: String,
    },
    /// A card of the page, or of the report.
    Card {
        page: Option<String>,
        field: String,
    },
}

/// One value to choose.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub label: String,
    pub value: Value,
}

/// How a choice is made.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// Values, all of them or the first ones (`more`); `single`: one at a time, and never none (`always`).
    List {
        items: Vec<Item>,
        more: bool,
        single: bool,
        always: bool,
    },
    /// The items of a slicer of several fields, a level under another; a choice is paths
    /// ([`bicraft_render::slicer_levels`]). `always`: never none.
    Levels {
        items: bicraft_render::words::Levels,
        always: bool,
    },
    /// Numbers between two ends, of which the slicer sets one or both.
    Range { ends: (f64, f64), sets: (bool, bool) },
    /// Days (serials) between two ends.
    Period { ends: (i64, i64), sets: (bool, bool) },
    /// Days counted from today.
    Relative,
    /// One value of a parameter, slid along them (`items`, in order); `rests`: its place while nothing is
    /// chosen.
    Slide { items: Vec<Item>, rests: usize },
    /// A text the values hold.
    Text,
    /// Said, and cleared, but not changed here.
    Said,
}

/// What is chosen.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Pick {
    #[default]
    All,
    Values {
        list: Vec<Value>,
        not: bool,
    },
    /// Numbers from, to.
    Numbers(Option<f64>, Option<f64>),
    /// Days from, to, both included.
    Days(Option<i64>, Option<i64>),
    /// A place in [`RELATIVE`].
    Relative(usize),
    /// What the values hold.
    Text(String),
    /// Another condition, as it is written.
    Other(String),
}

/// Something a reader may choose.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub of: Of,
    pub name: String,
    pub kind: Kind,
    pub now: Pick,
    /// Its author let nobody change it.
    pub locked: bool,
    /// How its values are written: format string, data type, culture.
    pub(crate) written: (String, String, String),
    /// Its slicer has a button of its own that applies it.
    button: bool,
}

/// The days counted from today that are offered: the range, how many, the unit as a card names
/// it ([`period`]: as a slicer does).
pub const RELATIVE: [(&str, u32, &str); 6] = [
    ("last", 7, "days"),
    ("last", 30, "days"),
    ("this", 1, "months"),
    ("last", 1, "calendar_months"),
    ("this", 1, "years"),
    ("last", 1, "calendar_years"),
];

/// A slicer's name of unit `unit`.
fn period(unit: &str) -> String {
    unit.replace('_', " ")
}

/// The words of [`RELATIVE`]'s place `i`.
pub fn relative_words(i: usize, l: Lang) -> &'static str {
    match i {
        0 => l.t("Last 7 days", "7 derniers jours"),
        1 => l.t("Last 30 days", "30 derniers jours"),
        2 => l.t("This month", "Ce mois-ci"),
        3 => l.t("Last month", "Mois dernier"),
        4 => l.t("This year", "Cette année"),
        _ => l.t("Last year", "Année dernière"),
    }
}

/// How long a period is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grain {
    Month,
    Quarter,
    Year,
    /// Two days one types.
    Free,
}

impl Grain {
    pub const ALL: [Grain; 4] = [Grain::Month, Grain::Quarter, Grain::Year, Grain::Free];

    pub fn words(self, l: Lang) -> &'static str {
        match self {
            Grain::Month => l.t("Month", "Mois"),
            Grain::Quarter => l.t("Quarter", "Trimestre"),
            Grain::Year => l.t("Year", "Année"),
            Grain::Free => l.t("Free", "Libre"),
        }
    }

    fn months(self) -> i64 {
        match self {
            Grain::Month | Grain::Free => 1,
            Grain::Quarter => 3,
            Grain::Year => 12,
        }
    }

    /// The first and last day of the period that holds `day`.
    pub fn around(self, day: i64) -> (i64, i64) {
        let n = self.months();
        let first = calendar::month_index(day).div_euclid(n).saturating_mul(n);
        (
            calendar::month_start(first),
            calendar::month_end(first.saturating_add(n - 1)),
        )
    }

    /// The periods that touch `ends`, the last one first, at most `most`.
    pub fn periods(self, ends: (i64, i64), most: usize) -> Vec<(i64, i64)> {
        let mut out = Vec::new();
        let mut at = self.around(ends.1);
        while out.len() < most && at.1 >= ends.0 {
            out.push(at);
            at = self.around(at.0.saturating_sub(1));
        }
        out
    }

    /// The period from `from` to `to`, when it is one.
    pub fn of(from: i64, to: i64) -> Option<Grain> {
        [Grain::Year, Grain::Quarter, Grain::Month]
            .into_iter()
            .find(|g| g.around(from) == (from, to))
    }
}

/// The words of the period from `first` to the end of its `grain`: `2026`, `Q1 2026`, `Mar 2026`.
pub fn period_words(grain: Grain, first: i64, l: Lang) -> String {
    let (y, m, _) = calendar::civil_from_serial(first);
    match grain {
        Grain::Year => y.to_string(),
        Grain::Quarter => {
            let n = (m - 1).div_euclid(3) + 1;
            crate::tr!(l, "Q{n} {year}", "T{n} {year}", n, year = y)
        }
        Grain::Month | Grain::Free => {
            let lang = visual_words::lang_of(l.tag());
            let name = usize::try_from(m - 1)
                .ok()
                .and_then(|i| visual_words::month_names(lang).get(i).copied())
                .unwrap_or("");
            visual_words::month_patterns(lang)
                .0
                .replace("{m}", name)
                .replace("{y}", &y.to_string())
        }
    }
}

/// `YYYY-MM-DD` of day `d`.
pub fn iso(d: i64) -> String {
    let (y, m, d) = calendar::civil_from_serial(d);
    format!("{y:04}-{m:02}-{d:02}")
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn is(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool) == Some(true)
}

impl Choice {
    /// A key that is the same from one snapshot to the next.
    pub fn is_of(&self, of: &Of) -> bool {
        self.of == *of
    }

    /// Whether something is left out by it now.
    pub fn in_use(&self) -> bool {
        self.now != Pick::All
    }

    /// Whether a reader may take its condition away.
    pub fn clears(&self) -> bool {
        !self.locked
            && !matches!(
                self.kind,
                Kind::List { always: true, .. } | Kind::Levels { always: true, .. }
            )
    }

    /// Whether item `v` is on under `pick`.
    pub fn on(&self, pick: &Pick, v: &Value) -> bool {
        match pick {
            Pick::Values { list, not } => list.iter().any(|x| same_value(x, v)) != *not,
            _ => false,
        }
    }

    /// `pick` once item `v` was touched. `apart`: the items are switches, all on while nothing is chosen.
    pub fn touched(&self, pick: &Pick, v: &Value, apart: bool) -> Pick {
        let Kind::List {
            items,
            more,
            single,
            always,
        } = &self.kind
        else {
            return pick.clone();
        };
        if *single {
            return match self.on(pick, v) && !always {
                true => Pick::All,
                false => Pick::Values {
                    list: vec![v.clone()],
                    not: false,
                },
            };
        }
        let (mut list, not) = match pick {
            Pick::Values { list, not } => (list.clone(), *not),
            _ => (Vec::new(), apart),
        };
        match list.iter().position(|x| same_value(x, v)) {
            Some(i) => {
                list.remove(i);
            }
            None if list.len() < MAX_ITEMS => list.push(v.clone()),
            None => {}
        }
        // every value named is as none: all of them, and a page of nothing is no choice either
        let every = !more && items.iter().all(|i| list.iter().any(|x| same_value(x, &i.value)));
        if list.is_empty() || every {
            Pick::All
        } else {
            Pick::Values { list, not }
        }
    }

    /// The paths of `pick` in a slicer of several fields, and whether they are those left out. Nothing chosen in
    /// a short one is every item on, as the switches of a list of one field ([`crate::phone_filters::switches`]).
    pub fn level_paths<'a>(&self, pick: &'a Pick) -> (&'a [Value], bool) {
        match (pick, &self.kind) {
            (Pick::Values { list, not }, _) => (list.as_slice(), *not),
            (_, Kind::Levels { items, .. }) => {
                let few = || items.items(Some(&[]), &[], false).len() <= crate::phone_filters::SWITCHES;
                (&[], !items.single && !items.more && few())
            }
            _ => (&[], false),
        }
    }

    /// `pick` once item `n` of a slicer of several fields was touched.
    pub fn level_touched(&self, pick: &Pick, n: &Node) -> Pick {
        let Kind::Levels { items, always } = &self.kind else {
            return pick.clone();
        };
        if items.single {
            return match n.state == 1 && !always {
                true => Pick::All,
                false => Pick::Values {
                    list: vec![Value::from(n.path.clone())],
                    not: false,
                },
            };
        }
        let (list, not) = self.level_paths(pick);
        let (list, not) = items.touched(list, not, n);
        // (nothing left ticked is no choice either: a page of nothing)
        let none = || {
            items
                .items(Some(&[]), &list, not)
                .iter()
                .all(|(n, _)| n.state == 0)
        };
        match list.is_empty() || none() {
            true => Pick::All,
            false => Pick::Values { list, not },
        }
    }

    /// Value `v` as the page writes it.
    pub fn label(&self, v: &Value, l: Lang) -> String {
        if let (Kind::Levels { items, .. }, Value::Array(path)) = (&self.kind, v) {
            // (an item under another says both: two years have a January)
            let one = |k: usize| {
                let here = path.get(..=k).unwrap_or_default();
                let last = here.last().unwrap_or(&Value::Null);
                match items.label(here) {
                    Some(t) => t.to_string(),
                    None => filters_pane::value_text(last, l),
                }
            };
            return (0..path.len()).map(one).collect::<Vec<_>>().join(" / ");
        }
        if let Kind::List { items, .. } | Kind::Slide { items, .. } = &self.kind
            && let Some(i) = items.iter().find(|i| same_value(&i.value, v))
        {
            return i.label.clone();
        }
        if v.is_null() {
            return filters_pane::value_text(v, l);
        }
        let (format, ty, culture) = &self.written;
        let text = bicraft_render::value_text(v, format, "column", ty, culture);
        if text.is_empty() {
            filters_pane::value_text(v, l)
        } else {
            text
        }
    }

    /// Day `d` as the page writes it.
    fn day_label(&self, d: i64) -> String {
        bicraft_render::value_text(&json!(iso(d)), "", "column", "dateTime", &self.written.2)
    }

    /// What `pick` says in a few words; `None`: nothing is chosen.
    pub fn short(&self, pick: &Pick, l: Lang) -> Option<String> {
        let clip = |t: String| crate::app::clip(&t, SHORT);
        let number = |x: f64| self.label(&json!(x), l);
        Some(match pick {
            Pick::All => return None,
            Pick::Values { list, not } => {
                // (what is left out of the first item is not one more)
                let first = clip(self.label(list.first()?, l));
                let n = list.len() - 1;
                match (not, n) {
                    (false, 0) => first,
                    (false, _) => format!("{first} +{n}"),
                    (true, 0) => crate::tr!(l, "All but {name}", "Tout sauf {name}", name = first),
                    (true, _) => {
                        crate::tr!(l, "All but {name} +{n}", "Tout sauf {name} +{n}", name = first, n)
                    }
                }
            }
            Pick::Numbers(Some(a), Some(b)) if a == b => number(*a),
            Pick::Numbers(Some(a), Some(b)) => format!("{} – {}", number(*a), number(*b)),
            Pick::Numbers(Some(a), None) => format!("≥ {}", number(*a)),
            Pick::Numbers(None, Some(b)) => format!("≤ {}", number(*b)),
            Pick::Days(Some(a), Some(b)) => match Grain::of(*a, *b) {
                Some(g) => period_words(g, *a, l),
                None if a == b => self.day_label(*a),
                None => format!("{} – {}", self.day_label(*a), self.day_label(*b)),
            },
            Pick::Days(Some(a), None) => format!("≥ {}", self.day_label(*a)),
            Pick::Days(None, Some(b)) => format!("≤ {}", self.day_label(*b)),
            Pick::Numbers(None, None) | Pick::Days(None, None) => return None,
            Pick::Relative(i) => relative_words(*i, l).to_string(),
            Pick::Text(t) => clip(format!("\u{201c}{t}\u{201d}")),
            Pick::Other(t) => clip(t.clone()),
        })
    }

    /// What a pill on the page says of what is chosen now: a number alone would say nothing without its name.
    pub fn pill(&self, l: Lang) -> Option<String> {
        let said = self.short(&self.now, l)?;
        let year = said.len() == 4 && said.starts_with(['1', '2']) && said.parse::<u32>().is_ok();
        let days = matches!(self.now, Pick::Days(..));
        if year || days || said.chars().any(char::is_alphabetic) {
            return Some(said);
        }
        let name = crate::app::clip(&self.name, SHORT);
        Some(crate::tr!(
            l,
            "{name}: {value}",
            "{name} : {value}",
            name,
            value = said
        ))
    }

    /// The `view.interact` action that makes `pick` the choice; `None`: it says nothing the engine takes.
    pub fn action(&self, pick: &Pick) -> Option<Value> {
        let blank = matches!(
            pick,
            Pick::All | Pick::Numbers(None, None) | Pick::Days(None, None)
        );
        let (page, field) = match &self.of {
            Of::Slicer { page, visual } => {
                let mut out = match pick {
                    _ if blank => json!({"action": "slicer_clear"}),
                    Pick::Values { list, not } => {
                        json!({"action": "slicer_set", "values": list, "inverted": not})
                    }
                    Pick::Numbers(a, b) => json!({"action": "slicer_range", "from": a, "to": b}),
                    Pick::Days(a, b) => {
                        json!({"action": "slicer_range", "from": a.map(iso), "to": b.map(iso)})
                    }
                    Pick::Text(t) => json!({"action": "slicer_text", "text": t}),
                    Pick::Relative(i) => {
                        let (range, n, unit) = RELATIVE.get(*i)?;
                        json!({"action": "slicer_relative", "range": range, "duration": n, "period": period(unit)})
                    }
                    _ => return None,
                };
                out["page"] = json!(page);
                out["visual"] = json!(visual);
                return Some(out);
            }
            Of::Card { page, field } => (page, field),
        };
        // (two conditions, or the one there is)
        let between = |all: [Option<Value>; 2]| {
            let mut all: Vec<Value> = all.into_iter().flatten().collect();
            match all.len() {
                1 => all.remove(0),
                _ => json!({"conditions": all, "logic": "and"}),
            }
        };
        let mut out = match pick {
            _ if blank => json!({"action": "filter_clear"}),
            Pick::Values { list, not } => {
                let mut o = json!({"action": "filter"});
                o[if *not { "not_in" } else { "in" }] = json!(list);
                o
            }
            Pick::Numbers(a, b) => between([
                a.map(|x| json!({"op": ">=", "value": x})),
                b.map(|x| json!({"op": "<=", "value": x})),
            ]),
            Pick::Days(a, b) => between([
                a.map(|x| json!({"op": ">=", "value": iso(x)})),
                // (the last day whole)
                b.map(|x| json!({"op": "<", "value": iso(x.saturating_add(1))})),
            ]),
            Pick::Relative(i) => {
                let (range, n, unit) = RELATIVE.get(*i)?;
                json!({"relative": {"range": range, "count": n, "unit": unit, "include_today": true}})
            }
            _ => return None,
        };
        if out.get("action").is_none() {
            out["action"] = json!("filter");
        }
        out["field"] = json!(field);
        if let Some(p) = page {
            out["page"] = json!(p);
        }
        Some(out)
    }
}

/// The actions that apply what `actions` changed on page `page` where a slicer waits for a button.
pub fn applied(app: &App, page: &str, actions: &[Value]) -> Vec<Value> {
    let slicer = |a: &Value| s(a, "action").starts_with("slicer_");
    if !actions.iter().any(slicer) {
        return Vec::new();
    }
    let snap = app.loaded.as_ref().map(|l| &l.snap);
    let one = snap
        .and_then(|s| s.pointer("/interaction/apply_pages")?.as_array())
        .is_some_and(|p| p.iter().any(|x| x.as_str() == Some(page)));
    if one {
        return vec![json!({"action": "apply_slicers", "page": page})];
    }
    let all = &app.phone.filters.choices;
    actions
        .iter()
        .filter(|a| slicer(a))
        .filter(|a| {
            all.iter()
                .any(|c| c.button && matches!(&c.of, Of::Slicer { visual, .. } if visual == s(a, "visual")))
        })
        .map(|a| json!({"action": "slicer_apply", "page": page, "visual": s(a, "visual")}))
        .collect()
}

/// A column of the snapshot's model.
fn column<'a>(snap: &'a Value, table: &str, name: &str) -> Option<&'a Value> {
    snap.pointer("/model/tables")?
        .as_array()?
        .iter()
        .find(|t| s(t, "name").eq_ignore_ascii_case(table))
        .and_then(|t| {
            list(t, "columns")
                .iter()
                .find(|c| s(c, "name").eq_ignore_ascii_case(name))
        })
}

fn written(snap: &Value, table: &str, name: &str) -> (String, String, String) {
    let c = column(snap, table, name).unwrap_or(&Value::Null);
    let culture = snap
        .pointer("/model/culture")
        .and_then(Value::as_str)
        .unwrap_or("en-US");
    (
        s(c, "format_string").to_string(),
        s(c, "data_type").to_string(),
        culture.to_string(),
    )
}

/// The choice of slicer `v` of page `page`; `None`: it has none a phone offers (no data).
fn of_slicer(snap: &Value, page: &str, v: &Value, fonts: &FontBook) -> Option<Choice> {
    if !bicraft_render::phone_page::piled(snap, v, fonts) {
        return None;
    }
    let sl = v.get("slicer")?;
    let fields = list(v, "fields");
    let field = fields.first()?;
    let header = Some(s(sl, "header_text")).filter(|t| !t.trim().is_empty());
    let title = v
        .pointer("/format/title/show")
        .and_then(Value::as_bool)
        .filter(|on| *on)
        .and_then(|_| v.get("title")?.as_str())
        .filter(|t| !t.trim().is_empty());
    // (of several fields, as the slicer's own header names them)
    let named = |f: &Value| match s(f, "label") {
        "" => s(f, "name").to_string(),
        t => t.to_string(),
    };
    let own = || fields.iter().take(8).map(named).collect::<Vec<_>>().join(", ");
    let name = header.or(title).map_or_else(own, str::to_string);
    let written = written(snap, s(field, "table"), s(field, "name"));
    let dates = written.1.eq_ignore_ascii_case("dateTime");
    let end = |of: &str, k: &str| sl.get(of).and_then(|r| r.get(k)).filter(|x| !x.is_null());
    let days = |of: &str, k: &str| end(of, k).and_then(Value::as_str).and_then(day);
    let numbers = |of: &str, k: &str| end(of, k).and_then(Value::as_f64).filter(|x| x.is_finite());
    let paths = list(sl, "paths");
    let selected = if paths.is_empty() {
        list(sl, "selected")
    } else {
        paths
    };
    // (a longer selection is cut in the snapshot: changed from here, it would lose the rest)
    let picked = match selected.len() {
        0 => match Some(s(sl, "search")).filter(|t| !t.is_empty()) {
            Some(t) => Pick::Other(t.to_string()),
            None => Pick::All,
        },
        n if n >= MAX_ITEMS => Pick::Other(format!("{n}+")),
        _ => Pick::Values {
            list: selected.to_vec(),
            not: is(sl, "inverted"),
        },
    };
    let (kind, now) = match s(sl, "mode") {
        _ if s(v, "type") == "textSlicer" => {
            let now = match s(sl, "search") {
                "" => Pick::All,
                t => Pick::Text(t.to_string()),
            };
            (Kind::Text, now)
        }
        "single" => {
            let (values, at) = bicraft_render::words::slider_values(snap, v, fonts)?;
            let rests = |x: &Value| values.iter().position(|v| same_value(v, x));
            let kind = Kind::Slide {
                rests: sl
                    .get("default")
                    .and_then(rests)
                    .or_else(|| rests(&at))
                    .unwrap_or(0),
                items: values
                    .iter()
                    .map(|v| Item {
                        label: bicraft_render::value_text(v, &written.0, "column", &written.1, &written.2),
                        value: v.clone(),
                    })
                    .collect(),
            };
            (kind, picked)
        }
        mode @ ("between" | "before" | "after") => {
            let sets = (mode != "before", mode != "after");
            if dates {
                let ends = (days("domain", "min")?, days("domain", "max")?);
                let now = (days("range", "from"), days("range", "to"));
                let now = if now == (None, None) {
                    Pick::All
                } else {
                    Pick::Days(now.0, now.1)
                };
                (Kind::Period { ends, sets }, now)
            } else {
                let ends = (numbers("domain", "min")?, numbers("domain", "max")?);
                let now = (numbers("range", "from"), numbers("range", "to"));
                let now = if now == (None, None) {
                    Pick::All
                } else {
                    Pick::Numbers(now.0, now.1)
                };
                (Kind::Range { ends, sets }, now)
            }
        }
        "relative" => {
            let now = match sl.get("relative") {
                None => Pick::All,
                Some(r) => {
                    let n = r.get("duration").and_then(Value::as_f64).unwrap_or(1.0);
                    let same = |x: &(&str, u32, &str)| {
                        x.0 == s(r, "range")
                            && period(x.2) == s(r, "period")
                            && (x.0 == "this" || (f64::from(x.1) - n).abs() < 0.5)
                    };
                    match RELATIVE.iter().position(same) {
                        Some(i) => Pick::Relative(i),
                        None => Pick::Other(format!("{} – {}", s(r, "from"), s(r, "to"))),
                    }
                }
            };
            (Kind::Relative, now)
        }
        _ if fields.len() > 1
            && let Some(items) = bicraft_render::words::slicer_levels(snap, v, fonts, None) =>
        {
            let always = is(sl, "strict_single");
            (Kind::Levels { items, always }, picked)
        }
        _ => {
            let (c, more) = bicraft_render::words::slicer_items(snap, v, fonts, None, MAX_ITEMS)?;
            let always = is(sl, "strict_single");
            let items = c.items.into_iter().map(|i| Item {
                label: i.label,
                value: i.value,
            });
            let kind = Kind::List {
                items: items.collect(),
                more,
                single: c.single,
                always,
            };
            (kind, picked)
        }
    };
    Some(Choice {
        of: Of::Slicer {
            page: page.to_string(),
            visual: s(v, "name").to_string(),
        },
        name,
        kind,
        now,
        locked: false,
        written,
        button: is(sl, "apply_button"),
    })
}

/// What a card's condition says of two ends: from, and up to (`true`: the end itself is left out).
type Ends = (Option<(Value, bool)>, Option<(Value, bool)>);

fn ends_of(c: &Card) -> Option<Ends> {
    if c.condition.get("logic").and_then(Value::as_str) == Some("or") {
        return None;
    }
    let one = std::slice::from_ref(&c.condition);
    let all = if c.condition.get("op").is_some() {
        one
    } else {
        list(&c.condition, "conditions")
    };
    let mut out: Ends = (None, None);
    for x in all {
        let value = x.get("value").filter(|v| !v.is_null())?.clone();
        let end = match s(x, "op") {
            ">=" => (&mut out.0, false),
            ">" => (&mut out.0, true),
            "<=" => (&mut out.1, false),
            "<" => (&mut out.1, true),
            _ => return None,
        };
        if end.0.replace((value, end.1)).is_some() {
            return None;
        }
    }
    (!all.is_empty()).then_some(out)
}

/// The choice of filter card `c`; `values`: those of its column, when they were read, and whether there are
/// more. `types`: the report lets a reader change a card's type.
fn of_card(
    snap: &Value,
    page: Option<&str>,
    c: &Card,
    values: Option<(&[Value], bool)>,
    types: bool,
    l: Lang,
) -> Choice {
    let written = written(
        snap,
        c.table.as_deref().unwrap_or(""),
        c.name.as_deref().unwrap_or(""),
    );
    let other = Pick::Other(filters_pane::summary(c, l));
    let numeric = matches!(
        written.1.to_ascii_lowercase().as_str(),
        "int64" | "double" | "decimal"
    );
    let known = values.filter(|v| !v.1).map(|v| v.0);
    let column = c.kind == "column";
    // a range is what such a card holds already, or may hold
    let ranged = column && (c.ty == "advanced" || (types && matches!(c.ty.as_str(), "none")));
    let ends = ends_of(c);
    let held = c.ty != "advanced" || ends.is_some();
    let by_days = || -> Option<(Kind, Pick)> {
        if !(ranged && c.date && held) {
            return None;
        }
        let days: Vec<i64> = known?.iter().filter_map(Value::as_str).filter_map(day).collect();
        let all = (*days.iter().min()?, *days.iter().max()?);
        let now = match &ends {
            Some((a, b)) if c.ty == "advanced" => {
                let of = |e: &Option<(Value, bool)>, by: i64| match e {
                    None => Some(None),
                    Some((v, out)) => day(v.as_str()?).map(|d| Some(if *out { d + by } else { d })),
                };
                Pick::Days(of(a, 1)?, of(b, -1)?)
            }
            _ => Pick::All,
        };
        Some((
            Kind::Period {
                ends: all,
                sets: (true, true),
            },
            now,
        ))
    };
    let by_numbers = || -> Option<(Kind, Pick)> {
        if !(ranged && numeric && held) {
            return None;
        }
        let all: Vec<f64> = known?.iter().filter_map(Value::as_f64).collect();
        let low = all.iter().copied().reduce(f64::min)?;
        let high = all.iter().copied().reduce(f64::max)?;
        let now = match &ends {
            // (an end left out is not one a slider says)
            Some((a, b)) if c.ty == "advanced" => {
                if [a, b].into_iter().flatten().any(|e| e.1) {
                    return None;
                }
                let of = |e: &Option<(Value, bool)>| match e {
                    None => Some(None),
                    Some((v, _)) => v.as_f64().map(Some),
                };
                Pick::Numbers(of(a)?, of(b)?)
            }
            _ => Pick::All,
        };
        Some((
            Kind::Range {
                ends: (low, high),
                sets: (true, true),
            },
            now,
        ))
    };
    let by_values = || -> Option<(Kind, Pick)> {
        if !column || !matches!(c.ty.as_str(), "basic" | "none") {
            return None;
        }
        let (key, not) = match c.condition.get("not_in") {
            Some(_) => ("not_in", true),
            None => ("in", false),
        };
        let picked = list(&c.condition, key).to_vec();
        // (without the column's values, those of the condition at least)
        let (all, more) = values.unwrap_or((&picked, true));
        if all.is_empty() {
            return None;
        }
        let label = |v: &Value| match v {
            Value::Null => filters_pane::value_text(v, l),
            _ => {
                let t = bicraft_render::value_text(v, &written.0, "column", &written.1, &written.2);
                if t.is_empty() {
                    filters_pane::value_text(v, l)
                } else {
                    t
                }
            }
        };
        let items = all.iter().take(MAX_ITEMS).map(|v| Item {
            label: label(v),
            value: v.clone(),
        });
        let kind = Kind::List {
            items: items.collect(),
            more: more || all.len() > MAX_ITEMS,
            single: c.single,
            always: false,
        };
        let now = if c.ty == "basic" && !picked.is_empty() {
            Pick::Values { list: picked, not }
        } else {
            Pick::All
        };
        Some((kind, now))
    };
    let by_today = || -> Option<(Kind, Pick)> {
        let r = c.condition.get("relative").filter(|_| c.ty == "relative")?;
        let n = r.get("count").and_then(Value::as_u64).unwrap_or(1);
        let today = r.get("include_today").and_then(Value::as_bool).unwrap_or(true);
        let same = |x: &(&str, u32, &str)| {
            x.0 == s(r, "range") && x.2 == s(r, "unit") && (x.0 == "this" || u64::from(x.1) == n)
        };
        let at = RELATIVE.iter().position(same).filter(|_| today);
        Some((Kind::Relative, at.map_or(other.clone(), Pick::Relative)))
    };
    let (kind, now) = by_today()
        .or_else(by_days)
        .or_else(by_numbers)
        .or_else(by_values)
        .unwrap_or_else(|| {
            // (numbers from and to are said in short, whether they are changed here or not)
            let number = |e: &Option<(Value, bool)>| match e {
                None => Some(None),
                Some((v, false)) => v.as_f64().map(Some),
                Some(_) => None,
            };
            let said = ends.as_ref().filter(|_| c.ty == "advanced");
            let said = said.and_then(|(a, b)| Some(Pick::Numbers(number(a)?, number(b)?)));
            let now = match c.ty.as_str() {
                "none" => Pick::All,
                _ => said.unwrap_or_else(|| other.clone()),
            };
            (Kind::Said, now)
        });
    Choice {
        of: Of::Card {
            page: page.map(str::to_string),
            field: c.field.clone(),
        },
        name: filters_pane::card_label(c, l),
        kind,
        now,
        locked: c.locked,
        written,
        button: false,
    }
}

/// The columns whose values a card of page `page` needs: the field as the card names it, table and column.
fn cards(app: &App, page: usize) -> Vec<(Option<String>, Card)> {
    let Some(snap) = app.loaded.as_ref().map(|l| &l.snap) else {
        return Vec::new();
    };
    if !crate::panes::filters_offered(app) {
        return Vec::new();
    }
    let p = snap
        .pointer(&format!("/report/pages/{page}"))
        .unwrap_or(&Value::Null);
    let mut out: Vec<(Option<String>, Card)> = Vec::new();
    for (of, all) in [
        (Some(s(p, "name").to_string()), p.get("filters")),
        (None, snap.pointer("/report/filters")),
    ] {
        let mut all = filters_pane::cards_of(all);
        filters_pane::mark_dates(&mut all, snap);
        // (what its author hid is not there; a card of points has no name a reader changes it by)
        let kept = all.into_iter().filter(|c| !c.hidden && c.kind != "points");
        out.extend(kept.map(|c| (of.clone(), c)));
    }
    out
}

/// The columns of the page's cards whose values are not read yet: the card's field, the table, the column.
pub(crate) fn unread(app: &App, page: usize, revision: u64) -> Vec<(String, String, String)> {
    cards(app, page)
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| c.kind == "column" && !c.locked)
        .filter(|c| {
            app.filters.values.get(&c.field).is_none_or(|v| v.0 != revision)
                && !app.filters.asked.contains(&(c.field.clone(), revision))
        })
        .filter_map(|c| Some((c.field.clone(), c.table?, c.name?)))
        .collect()
}

/// Everything a reader may choose on page `page`: what is in use first, what is locked after what is not, each
/// part in the page's own order.
pub(crate) fn of_page(app: &App, page: usize, fonts: &FontBook) -> Vec<Choice> {
    let Some(snap) = app.loaded.as_ref().map(|l| &l.snap) else {
        return Vec::new();
    };
    // (a viewer that takes no click has nothing to choose)
    if app.shell.view_only {
        return Vec::new();
    }
    let l = app.lang;
    let p = snap
        .pointer(&format!("/report/pages/{page}"))
        .unwrap_or(&Value::Null);
    let name = s(p, "name");
    let visuals = list(p, "visuals");
    let mut slicers: Vec<&Value> = visuals
        .iter()
        .take(2000)
        .filter(|v| !crate::recompose::hidden(visuals, v))
        .collect();
    let at = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    slicers.sort_by(|a, b| {
        at(a, "y")
            .total_cmp(&at(b, "y"))
            .then(at(a, "x").total_cmp(&at(b, "x")))
    });
    let mut out: Vec<Choice> = slicers
        .into_iter()
        .filter_map(|v| of_slicer(snap, name, v, fonts))
        .take(MAX_CHOICES)
        .collect();
    let revision = snap.get("revision").and_then(Value::as_u64).unwrap_or(0);
    let types = snap
        .pointer("/report/settings/allow_change_filter_types")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let reads = crate::ribbon::state(app, "column.values").is_ok();
    for (of, c) in cards(app, page) {
        if out.len() >= MAX_CHOICES {
            break;
        }
        let values = app
            .filters
            .values
            .get(&c.field)
            .filter(|v| v.0 == revision)
            .map(|v| (v.1.as_slice(), v.2));
        let choice = of_card(snap, of.as_deref(), &c, values, types, l);
        // (a card without a condition whose values cannot be read has nothing to say nor to choose)
        if choice.kind != Kind::Said || choice.in_use() || reads {
            out.push(choice);
        }
    }
    out.sort_by_key(|c| (!c.in_use(), c.locked));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(kind: Kind, of: Of) -> Choice {
        Choice {
            of,
            name: "Shop".into(),
            kind,
            now: Pick::All,
            locked: false,
            written: ("#,0".into(), "int64".into(), "en-US".into()),
            button: false,
        }
    }

    fn slicer() -> Of {
        Of::Slicer {
            page: "p".into(),
            visual: "v".into(),
        }
    }

    fn shops(single: bool, always: bool) -> Choice {
        let items = ["Lyon", "Paris", "Nice"].map(|n| Item {
            label: n.into(),
            value: json!(n),
        });
        choice(
            Kind::List {
                items: items.to_vec(),
                more: false,
                single,
                always,
            },
            slicer(),
        )
    }

    #[test]
    fn a_touch_adds_a_value_takes_it_away_and_never_leaves_none() {
        let c = shops(false, false);
        let one = c.touched(&Pick::All, &json!("Lyon"), false);
        assert_eq!(c.short(&one, Lang::En).as_deref(), Some("Lyon"));
        let two = c.touched(&one, &json!("Nice"), false);
        assert_eq!(c.short(&two, Lang::En).as_deref(), Some("Lyon +1"));
        assert_eq!(c.touched(&two, &json!("Paris"), false), Pick::All, "all of them");
        assert_eq!(c.touched(&one, &json!("Lyon"), false), Pick::All);
        // switches are all on until one is put off
        let but = c.touched(&Pick::All, &json!("Paris"), true);
        assert!(!c.on(&but, &json!("Paris")) && c.on(&but, &json!("Lyon")));
        assert_eq!(c.short(&but, Lang::En).as_deref(), Some("All but Paris"));
        // one at a time, and one always when its author wants it
        let c = shops(true, false);
        let a = c.touched(&one, &json!("Paris"), false);
        assert_eq!(c.short(&a, Lang::En).as_deref(), Some("Paris"));
        assert_eq!(c.touched(&a, &json!("Paris"), false), Pick::All);
        let c = shops(true, true);
        assert_eq!(c.touched(&a, &json!("Paris"), false), a);
        assert!(!c.clears());
    }

    #[test]
    fn a_number_on_a_pill_has_its_name_a_year_does_not() {
        let mut c = shops(false, false);
        let mut said = |v: Value| {
            c.now = Pick::Values {
                list: vec![v],
                not: false,
            };
            c.written.0 = "0".into();
            c.pill(Lang::En).unwrap()
        };
        assert_eq!(said(json!("Lyon")), "Lyon");
        assert_eq!(said(json!(0)), "Shop: 0");
        assert_eq!(said(json!(2026)), "2026");
    }

    #[test]
    fn periods_are_whole_months_quarters_and_years() {
        let at = |t: &str| day(t).unwrap();
        for (g, day, first, last) in [
            (Grain::Month, "2024-02-10", "2024-02-01", "2024-02-29"),
            (Grain::Quarter, "2025-12-31", "2025-10-01", "2025-12-31"),
            (Grain::Quarter, "2025-02-28", "2025-01-01", "2025-03-31"),
            (Grain::Year, "2025-07-14", "2025-01-01", "2025-12-31"),
        ] {
            let (a, b) = g.around(at(day));
            assert_eq!((iso(a), iso(b)), (first.to_string(), last.to_string()));
            assert_eq!(Grain::of(a, b), Some(g));
        }
        assert_eq!(Grain::of(at("2025-01-02"), at("2025-01-31")), None);
        let all = Grain::Quarter.periods((at("2025-03-31"), at("2026-01-01")), 50);
        assert_eq!(all.len(), 5, "{all:?}");
        assert!(
            all.windows(2).all(|w| w[1].1 + 1 == w[0].0),
            "one after the other"
        );
        assert_eq!(
            period_words(Grain::Quarter, at("2026-04-01"), Lang::Fr),
            "T2 2026"
        );
        assert_eq!(day("2025-02-30"), None);
        assert_eq!(day("é025-02-30"), None);
    }

    #[test]
    fn a_card_and_a_slicer_ask_the_engine_for_the_same_days() {
        let days = Pick::Days(day("2025-01-01"), day("2025-03-31"));
        let ends = (0, 1);
        let kind = Kind::Period {
            ends,
            sets: (true, true),
        };
        let a = choice(kind.clone(), slicer()).action(&days).unwrap();
        assert_eq!(
            (&a["from"], &a["to"]),
            (&json!("2025-01-01"), &json!("2025-03-31"))
        );
        let card = Of::Card {
            page: None,
            field: "Sales[Day]".into(),
        };
        let a = choice(kind, card).action(&days).unwrap();
        // (the last day whole, whatever its hour)
        assert_eq!(a["conditions"][1], json!({"op": "<", "value": "2025-04-01"}));
        assert!(a.get("page").is_none(), "a card of every page: {a}");
    }
}
