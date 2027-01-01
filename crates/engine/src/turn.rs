//! A report read from right to left, written so that Power BI Desktop shows it so (G256 stage 2,
//! `report.turn_for_desktop`, off by default). The session always holds the author's report: a save
//! writes it turned ([`for_file`]) with the settings Desktop has (`crate::turn_rules`), and every
//! reader of a file turns it back ([`from_file`]) by the record each page and visual then carries. A
//! setting changed in Desktop in between is kept, read on its other side. The design is in
//! `docs/dev/right-to-left.md`.
//!
//! Role: convert report layout (desktop-compatible)

use std::borrow::Cow;

use bicraft_model::SemanticModel;
use bicraft_report::{FieldRef, Page, Properties, Report, Visual, query};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::direction::{PAGE_MARK, VISUAL_MARK};
use crate::params::{allow, opt_bool};
use crate::report::parts;
use crate::theme::Theme;
use crate::turn_rules::{self as rules, GROUPS, Kind, Rule, literal, mirror};

/// The report's annotation that turns the option on.
const OPTION: &str = "BIcraft_TurnForDesktop";
/// The annotation of a turned page or visual, its record (JSON).
const RECORD: &str = "BIcraft_Turned";
/// The start of the ids that hold the record a second time, `<part>/<parts>:<text>` after it: Desktop
/// leaves the annotations out of what it copies and keeps an entry without properties scoped to an
/// id, as `crate::direction` does. One of 491 characters was kept whole
/// (docs/dev/right-to-left.md), so a longer record is cut.
const MARK: &str = "BIcraft_Turned:";
/// Characters of the record in one id.
const PART: usize = 400;
/// Most ids read or written for one record; a longer one is in the annotation alone.
const MAX_PARTS: usize = 64;
/// Most settings one visual's record holds.
const MAX_SETTINGS: usize = 2000;
/// Positions closer than this are the same (a file's numbers are rounded).
const SAME_PLACE: f64 = 0.01;
/// What a text starts and ends with to be laid out from right to left in Desktop.
const EMBED: char = '\u{202b}';
const EMBED_END: char = '\u{202c}';

// ---------------------------------------------------------------------------------------------
// The option
// ---------------------------------------------------------------------------------------------

fn named(a: &Value, name: &str) -> bool {
    a.get("name").and_then(Value::as_str) == Some(name)
}

/// The value of annotation `name` in `extra`.
pub(crate) fn annotation<'a>(extra: &'a Properties, name: &str) -> Option<&'a str> {
    let list = extra.get("annotations")?.as_array()?;
    list.iter().find(|a| named(a, name))?.get("value")?.as_str()
}

/// Whether the report is written turned for Desktop.
pub(crate) fn on(r: &Report) -> bool {
    annotation(&r.extra, OPTION) == Some("true")
}

/// Whether a save writes the report for the model's sake alone: its language and its columns' types
/// decide what is turned.
pub(crate) fn follows_model(r: &Report) -> bool {
    on(r)
}

pub(crate) fn set_on(r: &mut Report, value: bool) {
    if value != on(r) {
        drop_annotation(&mut r.extra, OPTION, true);
        if value {
            add_annotation(&mut r.extra, OPTION, "true");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The record: an annotation, and ids in an object Desktop knows
// ---------------------------------------------------------------------------------------------

/// Adds an annotation at the end of the list; `None` when `annotations` is no list, else whether the
/// list is new.
pub(crate) fn add_annotation(extra: &mut Properties, name: &str, value: &str) -> Option<bool> {
    let new = !extra.contains_key("annotations");
    let list = extra
        .entry("annotations")
        .or_insert_with(|| json!([]))
        .as_array_mut()?;
    list.push(json!({"name": name, "value": value}));
    Some(new)
}

/// Removes annotation `name`, and the list it leaves empty when `whole`.
pub(crate) fn drop_annotation(extra: &mut Properties, name: &str, whole: bool) {
    let Some(list) = extra.get_mut("annotations").and_then(Value::as_array_mut) else {
        return;
    };
    list.retain(|a| !named(a, name));
    if whole && list.is_empty() {
        extra.shift_remove("annotations");
    }
}

/// `text` with every character but letters, digits and `.-_` of ASCII as `%XX`.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn unescape(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let digit = |b: Option<u8>| char::from(b?).to_digit(16);
        let high = digit(bytes.next())?;
        let low = digit(bytes.next())?;
        out.push(u8::try_from(high.checked_mul(16)?.checked_add(low)?).ok()?);
    }
    String::from_utf8(out).ok()
}

/// The entries that hold `record` in ids; none when it is too long.
fn marks(record: &str) -> Vec<Value> {
    let text = escape(record);
    // ASCII: cut at any byte
    let parts: Vec<&str> = text
        .as_bytes()
        .chunks(PART)
        .filter_map(|c| std::str::from_utf8(c).ok())
        .collect();
    let n = parts.len();
    if n > MAX_PARTS {
        return Vec::new();
    }
    let entry = |(i, part): (usize, &&str)| {
        let id = format!("{MARK}{}/{n}:{part}", i.saturating_add(1));
        json!({"selector": {"id": id}, "properties": {}})
    };
    parts.iter().enumerate().map(entry).collect()
}

/// As `direction::mark_value` for its own mark: what follows [`MARK`] in an entry's id.
fn mark_text(entry: &Value) -> Option<&str> {
    entry.get("selector")?.get("id")?.as_str()?.strip_prefix(MARK)
}

/// The record the ids of `list` hold, when all its parts are there.
fn marked(list: &[Value]) -> Option<String> {
    let mut parts: Vec<(usize, usize, &str)> = list
        .iter()
        .filter_map(mark_text)
        .take(MAX_PARTS)
        .filter_map(|t| {
            let (at, text) = t.split_once(':')?;
            let (i, n) = at.split_once('/')?;
            Some((i.parse().ok()?, n.parse().ok()?, text))
        })
        .collect();
    parts.sort_unstable();
    parts.dedup();
    let n = parts.first()?.1;
    let whole = parts.len() == n
        && parts
            .iter()
            .enumerate()
            .all(|(i, (at, of, _))| *at == i.saturating_add(1) && *of == n);
    if !whole {
        return None;
    }
    unescape(&parts.iter().map(|(.., t)| *t).collect::<String>())
}

/// Writes `record`, with what it makes in the file added to it: `a`, a new list of annotations; `m`,
/// what of the ids' object is new (see [`put`]).
fn keep(
    extra: Option<&mut Properties>,
    within: Option<&mut Properties>,
    [group, object]: [&str; 2],
    mut record: Map<String, Value>,
) {
    let level = within.as_deref().map(|w| match w.get(group) {
        None => 4,
        Some(g) if g.get(object).is_none() => 3,
        Some(_) => 0,
    });
    if let Some(level) = level.filter(|l| *l > 0) {
        record.insert("m".into(), json!(level));
    }
    if extra.as_deref().is_some_and(|e| !e.contains_key("annotations")) {
        record.insert("a".into(), json!(1));
    }
    let text = Value::Object(record).to_string();
    if let Some(extra) = extra {
        add_annotation(extra, RECORD, &text);
    }
    if let Some(within) = within
        && let Some(o) = within.entry(group).or_insert_with(|| json!({})).as_object_mut()
        && let Some(list) = o.entry(object).or_insert_with(|| json!([])).as_array_mut()
    {
        list.extend(marks(&text));
    }
}

/// Takes the record out: the annotation's, else the ids'.
fn take(
    extra: &mut Properties,
    within: &mut Properties,
    [group, object]: [&str; 2],
) -> Option<Map<String, Value>> {
    let parse = |t: &str| match serde_json::from_str(t) {
        Ok(Value::Object(m)) => Some(m),
        _ => None,
    };
    let list = |w: &Properties| w.get(group)?.get(object)?.as_array().cloned();
    let ids = list(within).unwrap_or_default();
    let has_ids = ids.iter().any(|e| mark_text(e).is_some());
    let noted = annotation(extra, RECORD);
    if noted.is_none() && !has_ids {
        return None;
    }
    let record = noted
        .and_then(parse)
        .or_else(|| marked(&ids).as_deref().and_then(parse));
    let new = |k: &str| record.as_ref().and_then(|r| r.get(k)).and_then(Value::as_u64);
    drop_annotation(extra, RECORD, new("a").is_some());
    if has_ids {
        let level = new("m").unwrap_or(0);
        if let Some(o) = within.get_mut(group).and_then(Value::as_object_mut) {
            if let Some(l) = o.get_mut(object).and_then(Value::as_array_mut) {
                l.retain(|e| mark_text(e).is_none());
            }
            tidy(o, object, level);
        }
        tidy_group(within, group, level);
    }
    // a record that does not read says nothing, but what it marks was turned
    Some(record.unwrap_or_default())
}

/// Removes `o`'s `object` when it is an empty list a level from 3 made.
fn tidy(o: &mut Map<String, Value>, object: &str, level: u64) {
    if level >= 3 && o.get(object).and_then(Value::as_array).is_some_and(Vec::is_empty) {
        o.shift_remove(object);
    }
}

/// Removes `within`'s `group` when it is an empty object a level of 4 made.
fn tidy_group(within: &mut Properties, group: &str, level: u64) {
    if level >= 4
        && within
            .get(group)
            .and_then(Value::as_object)
            .is_some_and(Map::is_empty)
    {
        within.shift_remove(group);
    }
}

// ---------------------------------------------------------------------------------------------
// One setting
// ---------------------------------------------------------------------------------------------

/// A setting's place: its group, object, property and its entry's selector (`Null`: none).
struct At<'a> {
    group: usize,
    object: &'a str,
    property: &'a str,
    selector: &'a Value,
}

impl At<'_> {
    fn is(&self, entry: &Value) -> bool {
        entry.get("selector").unwrap_or(&Value::Null) == self.selector
    }

    fn entry<'v>(&self, v: &'v mut Visual) -> Option<&'v mut Value> {
        let list = v
            .visual_extra
            .get_mut(*GROUPS.get(self.group)?)?
            .get_mut(self.object)?
            .as_array_mut()?;
        list.iter_mut().find(|e| self.is(e))
    }

    fn properties<'v>(&self, v: &'v mut Visual) -> Option<&'v mut Map<String, Value>> {
        self.entry(v)?.get_mut("properties")?.as_object_mut()
    }
}

pub(crate) fn expr(value: &str) -> Value {
    json!({"expr": {"Literal": {"Value": value}}})
}

/// Sets a property that is not set. What it had to make: 1 the property, 2 its entry, 3 the object, 4
/// the group; `None`, nothing written, when what is there has another shape.
fn put(v: &mut Visual, at: &At<'_>, value: &str) -> Option<u64> {
    let group = *GROUPS.get(at.group)?;
    if let Some(p) = at.properties(v) {
        if p.contains_key(at.property) {
            return None;
        }
        p.insert(at.property.into(), expr(value));
        return Some(1);
    }
    if at.entry(v).is_some() {
        return None;
    }
    let level = match v.visual_extra.get(group) {
        None => 4,
        Some(g) if g.get(at.object).is_none() => 3,
        Some(_) => 2,
    };
    let objects = v
        .visual_extra
        .entry(group)
        .or_insert_with(|| json!({}))
        .as_object_mut()?;
    let list = objects
        .entry(at.object)
        .or_insert_with(|| json!([]))
        .as_array_mut()?;
    let mut properties = Map::new();
    properties.insert(at.property.into(), expr(value));
    let mut entry = Map::new();
    if !at.selector.is_null() {
        entry.insert("selector".into(), at.selector.clone());
    }
    entry.insert("properties".into(), Value::Object(properties));
    // Desktop lists the entry without selector first
    let first = if at.selector.is_null() { 0 } else { list.len() };
    list.insert(first, Value::Object(entry));
    Some(level)
}

/// Takes a property [`put`] wrote away, with what it made.
fn unput(v: &mut Visual, at: &At<'_>, level: u64) {
    let Some(group) = GROUPS.get(at.group) else {
        return;
    };
    let Some(p) = at.properties(v) else { return };
    p.shift_remove(at.property);
    let empty = p.is_empty();
    if level < 2 || !empty {
        return;
    }
    if let Some(o) = v.visual_extra.get_mut(*group).and_then(Value::as_object_mut) {
        if let Some(l) = o.get_mut(at.object).and_then(Value::as_array_mut)
            && let Some(i) = l.iter().position(|e| at.is(e))
        {
            l.remove(i);
        }
        tidy(o, at.object, level);
    }
    tidy_group(&mut v.visual_extra, group, level);
}

/// The settings turned on one visual, in the order they were written.
#[derive(Default)]
struct Settings(Vec<Value>);

impl Settings {
    /// Records that `at` was `before` (a literal, or a number: not set, and what [`put`] made) and
    /// `written` now.
    fn add(&mut self, at: &At<'_>, before: Value, written: &str) {
        self.0.push(json!([
            at.group,
            at.object,
            at.property,
            at.selector,
            before,
            written
        ]));
    }

    /// Turns the values that the entries of `r`'s object set. `columns` has, by selector, what an
    /// `'Auto'` alignment is the other side of.
    fn turn_set(&mut self, v: &mut Visual, r: &Rule, columns: &[(Value, &'static str)]) {
        let Rule {
            group,
            object,
            property,
            kind,
            ..
        } = *r;
        let list = GROUPS
            .get(group)
            .and_then(|g| v.visual_extra.get_mut(*g))
            .and_then(|g| g.get_mut(object))
            .and_then(Value::as_array_mut);
        let mut seen: Vec<Value> = Vec::new();
        for e in list.into_iter().flatten().take(MAX_SETTINGS) {
            let selector = e.get("selector").cloned().unwrap_or(Value::Null);
            // two entries of one selector: the first is the one read back
            if seen.contains(&selector) {
                continue;
            }
            seen.push(selector.clone());
            let Some(p) = e.get_mut("properties").and_then(|p| p.get_mut(property)) else {
                continue;
            };
            let Some(before) = literal(p).map(str::to_string) else {
                continue;
            };
            let column = columns.iter().find(|(s, _)| before == "'Auto'" && *s == selector);
            let written = match (kind, column) {
                (Kind::Own, _) => Some("'rtl'").filter(|w| *w != before),
                (_, Some((_, w))) => Some(*w),
                _ => mirror(kind, &before),
            };
            if let Some(written) = written {
                *p = expr(written);
                let at = At {
                    group,
                    object,
                    property,
                    selector: &selector,
                };
                self.add(&at, json!(before), written);
            }
        }
    }

    /// Sets `at` to `written` when it is not set.
    fn turn_unset(&mut self, v: &mut Visual, at: &At<'_>, written: Option<&'static str>) {
        if let Some(w) = written
            && self.0.len() < MAX_SETTINGS
            && let Some(level) = put(v, at, w)
        {
            self.add(at, json!(level), w);
        }
    }
}

/// Every setting of `v`'s type, turned.
fn turn_settings(v: &mut Visual, theme: Option<&Theme>, model: Option<&SemanticModel>) -> Vec<Value> {
    let mut out = Settings::default();
    let state = json!({"id": "default"});
    let list: Vec<_> = rules::rules(v, model).map(|r| (r, r.written(v, theme))).collect();
    for (r, unset) in list {
        out.turn_set(v, &r, &[]);
        let at = At {
            group: r.group,
            object: r.object,
            property: r.property,
            selector: if r.state { &state } else { &Value::Null },
        };
        out.turn_unset(v, &at, unset);
    }
    if v.visual_type.as_deref() == Some("tableEx") {
        let c = rules::COLUMN;
        let columns: Vec<(Value, &'static str)> = query_refs(v)
            .into_iter()
            .map(|(r, f)| (json!({"metadata": r}), rules::column_written(&f, model)))
            .collect();
        out.turn_set(v, &c, &columns);
        for (selector, written) in &columns {
            let at = At {
                group: c.group,
                object: c.object,
                property: c.property,
                selector,
            };
            out.turn_unset(v, &at, Some(*written));
        }
    }
    out.0
}

/// The `queryRef` and field of each projection of `v`'s query.
fn query_refs(v: &Visual) -> Vec<(String, FieldRef)> {
    let state = v.visual_extra.get("query").and_then(|q| q.get("queryState"));
    let roles = state.and_then(Value::as_object).into_iter().flat_map(Map::values);
    roles
        .filter_map(|r| r.get("projections")?.as_array())
        .flatten()
        .filter_map(|p| {
            let r = p.get("queryRef")?.as_str()?.to_string();
            Some((r, query::field_ref(p.get("field"))))
        })
        .collect()
}

/// Turns one recorded setting back: to the author's when it is still as written, else to the other
/// side of what was chosen in Desktop.
fn restore(v: &mut Visual, setting: &Value) -> Option<()> {
    let s = setting.as_array()?;
    let group = usize::try_from(s.first()?.as_u64()?).ok()?;
    let at = At {
        group,
        object: s.get(1)?.as_str()?,
        property: s.get(2)?.as_str()?,
        selector: s.get(3)?,
    };
    let (before, written) = (s.get(4)?, s.get(5)?.as_str()?);
    let kind = rules::named(group, at.object, at.property)?;
    let one_way = matches!(kind, Kind::Grow | Kind::Own);
    let set = at.properties(v).and_then(|p| p.get(at.property).cloned());
    let Some(now) = set else {
        // reset in Desktop, which then shows what the turned value is the other side of
        if one_way {
            return Some(());
        }
        let unset = rules::unset(v, group, at.object, at.property)?;
        let author = match before {
            Value::String(_) => mirror(kind, unset?)?,
            _ => written,
        };
        put(v, &at, author);
        return Some(());
    };
    let now = literal(&now)?;
    let author = if now == written {
        match before {
            Value::String(b) => b.as_str(),
            level => {
                unput(v, &at, level.as_u64().unwrap_or(1));
                return Some(());
            }
        }
    } else if one_way {
        return Some(());
    } else {
        mirror(kind, now)?
    };
    let author = expr(author);
    at.properties(v)?.insert(at.property.into(), author);
    Some(())
}

// ---------------------------------------------------------------------------------------------
// Fields and sort
// ---------------------------------------------------------------------------------------------

/// Reverses the fields of `role`, field parameters' ranges with them. Twice gives them back.
fn reverse_fields(v: &mut Visual, role: &str) -> Option<()> {
    let state = v
        .visual_extra
        .get_mut("query")?
        .get_mut("queryState")?
        .get_mut(role)?
        .as_object_mut()?;
    let list = state.get_mut("projections")?.as_array_mut()?;
    let n = u64::try_from(list.len()).ok()?;
    if n < 2 {
        return None;
    }
    list.reverse();
    if let Some(ranges) = state.get_mut("fieldParameters").and_then(Value::as_array_mut) {
        ranges.reverse();
        for r in ranges {
            let number = |k: &str| r.get(k).and_then(Value::as_u64);
            if let (Some(i), Some(len)) = (number("index"), number("length"))
                && let Some(i) = i.checked_add(len).and_then(|end| n.checked_sub(end))
                && let Some(o) = r.as_object_mut()
            {
                o.insert("index".into(), json!(i));
            }
        }
    }
    v.fields = query::derive(v.visual_extra.get("query"));
    Some(())
}

/// The sort written for a visual that has none: a table's by its columns in the author's order, a
/// chart's by its categories from the last to the first.
fn unsorted(v: &Visual) -> Option<Value> {
    let table = v.visual_type.as_deref() == Some("tableEx");
    let (role, direction) = if table {
        ("Values", "Ascending")
    } else {
        ("Category", "Descending")
    };
    let list = v
        .visual_extra
        .get("query")?
        .get("queryState")?
        .get(role)?
        .get("projections")?
        .as_array()?;
    let drilled = !table && list.iter().any(is_active);
    let sort: Vec<Value> = list
        .iter()
        .filter(|p| !drilled || is_active(p))
        .filter_map(|p| p.get("field"))
        .filter(|f| !table || groups_rows(f))
        .map(|f| json!({"field": f, "direction": direction}))
        .collect();
    (!sort.is_empty()).then(|| json!({"sort": sort}))
}

/// Whether a table's field `f` makes its rows: a column, or a level of a hierarchy.
fn groups_rows(f: &Value) -> bool {
    match query::field_ref(Some(f)) {
        FieldRef::Column { .. } => true,
        FieldRef::Other { raw } => query::hierarchy_level(&raw).is_some(),
        _ => false,
    }
}

fn is_active(projection: &Value) -> bool {
    projection.get("active").and_then(Value::as_bool) == Some(true)
}

/// Sorts each field of `query`'s sort the other way; `None`, nothing changed, when one has no known
/// direction.
fn flip_sort(query: &mut Value) -> Option<()> {
    let list = query.get_mut("sortDefinition")?.get_mut("sort")?.as_array_mut()?;
    let other = |s: &Value| match s.get("direction")?.as_str()? {
        "Ascending" => Some("Descending"),
        "Descending" => Some("Ascending"),
        _ => None,
    };
    let turned: Option<Vec<&str>> = list.iter().map(other).collect();
    for (s, d) in list.iter_mut().zip(turned?) {
        s.as_object_mut()?.insert("direction".into(), json!(d));
    }
    Some(())
}

/// The sort's place in a record: it was absent, it was sorted the other way, and so but marked as the
/// default one, which Desktop may choose again.
const SORT_ABSENT: u64 = 1;
const SORT_FLIPPED: u64 = 2;
const SORT_WAS_DEFAULT: u64 = 3;

fn default_sort(query: &mut Value) -> Option<&mut Value> {
    query.get_mut("sortDefinition")?.get_mut("isDefaultSort")
}

/// Writes the sort that keeps a table's rows in the author's order, or a chart's categories in the
/// opposite one.
fn turn_sort(v: &mut Visual, model: Option<&SemanticModel>) -> Option<u64> {
    let table = v.visual_type.as_deref() == Some("tableEx");
    if !table && !rules::sorted(v, model) {
        return None;
    }
    let absent = unsorted(v);
    let q = v.visual_extra.get_mut("query")?;
    if q.get("sortDefinition").is_none() {
        q.as_object_mut()?.insert("sortDefinition".into(), absent?);
        return Some(SORT_ABSENT);
    }
    if table {
        return None;
    }
    flip_sort(q)?;
    match default_sort(q) {
        Some(d) if *d == json!(true) => {
            *d = json!(false);
            Some(SORT_WAS_DEFAULT)
        }
        _ => Some(SORT_FLIPPED),
    }
}

/// Turns a recorded sort back; the fields are the author's again.
fn restore_sort(v: &mut Visual, how: u64) -> Option<()> {
    let table = v.visual_type.as_deref() == Some("tableEx");
    let absent = unsorted(v);
    let q = v.visual_extra.get_mut("query")?;
    if how == SORT_ABSENT && absent.is_some() && q.get("sortDefinition") == absent.as_ref() {
        q.as_object_mut()?.shift_remove("sortDefinition");
        return Some(());
    }
    if table {
        return Some(());
    }
    if how == SORT_WAS_DEFAULT
        && let Some(d) = default_sort(q)
        && *d == json!(false)
    {
        *d = json!(true);
    }
    flip_sort(q)
}

// ---------------------------------------------------------------------------------------------
// Texts of the author
// ---------------------------------------------------------------------------------------------

/// `text` laid out from right to left in Desktop; `None` for one that starts in another script or that
/// its author already marked.
fn embedded(text: &str) -> Option<String> {
    let marked = |c: char| matches!(c, EMBED | EMBED_END | '\u{202a}' | '\u{2066}'..='\u{2069}');
    if text.contains(marked) || bicraft_render::bidi::paragraph(text) != Some(true) {
        return None;
    }
    Some(format!("{EMBED}{text}{EMBED_END}"))
}

fn stripped(text: &str) -> &str {
    let t = text.strip_prefix(EMBED).unwrap_or(text);
    t.strip_suffix(EMBED_END).unwrap_or(t)
}

/// The `text` property of a title or subtitle written as a text.
fn title_text<'a>(v: &'a mut Visual, object: &str) -> Option<&'a mut Value> {
    v.visual_extra
        .get_mut(VISUAL_MARK[0])?
        .get_mut(object)?
        .get_mut(0)?
        .get_mut("properties")?
        .get_mut("text")
}

/// The paragraphs of a text box.
fn paragraphs(v: &mut Visual) -> Option<&mut Vec<Value>> {
    if v.visual_type.as_deref() != Some("textbox") {
        return None;
    }
    v.visual_extra
        .get_mut(GROUPS[0])?
        .get_mut("general")?
        .get_mut(0)?
        .get_mut("properties")?
        .get_mut("paragraphs")?
        .as_array_mut()
}

/// The runs of `paragraph` that are plain texts.
fn runs(paragraph: &Value) -> Option<Vec<&str>> {
    let runs = paragraph.get("textRuns")?.as_array()?;
    runs.iter().map(|r| r.get("value")?.as_str()).collect()
}

/// Marks the texts written by the author that start in Arabic or Hebrew: `t` the title's, `s` the
/// subtitle's, `p` a text box's paragraphs.
fn turn_texts(v: &mut Visual) -> String {
    let mut done = String::new();
    for (object, key) in [("title", 't'), ("subTitle", 's')] {
        if let Some(p) = title_text(v, object)
            && let Some(quoted) = literal(p)
            && let Some(text) = quoted.strip_prefix('\'').and_then(|t| t.strip_suffix('\''))
            && let Some(new) = embedded(text)
        {
            *p = expr(&format!("'{new}'"));
            done.push(key);
        }
    }
    if let Some(list) = paragraphs(v) {
        let texts: Vec<String> = list
            .iter()
            .map(|p| runs(p).map(|r| r.concat()).unwrap_or_default())
            .collect();
        // one the author marked: theirs could not be told from ours
        if !texts.iter().any(|t| t.contains([EMBED, EMBED_END])) {
            for (p, text) in list.iter_mut().zip(&texts) {
                if embedded(text).is_some() && embed_runs(p).is_some() && !done.contains('p') {
                    done.push('p');
                }
            }
        }
    }
    done
}

/// Marks the start of a paragraph's first run and the end of its last.
fn embed_runs(paragraph: &mut Value) -> Option<()> {
    let runs = paragraph.get_mut("textRuns")?.as_array_mut()?;
    let first = runs.first_mut()?.get_mut("value")?;
    *first = json!(format!("{EMBED}{}", first.as_str()?));
    let last = runs.last_mut()?.get_mut("value")?;
    *last = json!(format!("{}{EMBED_END}", last.as_str()?));
    Some(())
}

fn restore_texts(v: &mut Visual, done: &str) {
    for (object, key) in [("title", 't'), ("subTitle", 's')] {
        if done.contains(key)
            && let Some(p) = title_text(v, object)
            && let Some(quoted) = literal(p)
            && let Some(text) = quoted.strip_prefix('\'').and_then(|t| t.strip_suffix('\''))
        {
            *p = expr(&format!("'{}'", stripped(text)));
        }
    }
    if !done.contains('p') {
        return;
    }
    // Desktop may cut a paragraph in two where it was edited: each mark goes on its own
    for run in paragraphs(v)
        .into_iter()
        .flatten()
        .filter_map(|p| p.get_mut("textRuns")?.as_array_mut())
        .flatten()
    {
        if let Some(value) = run.get_mut("value")
            && let Some(text) = value.as_str()
        {
            let new = json!(stripped(text));
            *value = new;
        }
    }
}

/// Aligns a text box's paragraphs from the other side. Its own kind of setting: `{"p": [..]}` in the
/// record, per paragraph what it was (`null`: not set).
fn turn_paragraphs(v: &mut Visual) -> Option<Value> {
    let list = paragraphs(v)?;
    let was: Vec<Value> = list
        .iter()
        .map(|p| p.get(PARAGRAPH_SIDE).cloned().unwrap_or(Value::Null))
        .collect();
    for p in list.iter_mut() {
        flip_paragraph(p);
    }
    Some(Value::Array(was))
}

const PARAGRAPH_SIDE: &str = "horizontalTextAlignment";

fn flip_paragraph(p: &mut Value) {
    let other = match p.get(PARAGRAPH_SIDE).map(|a| a.as_str().unwrap_or("")) {
        None | Some("left") => "right",
        Some("right") => "left",
        Some(_) => return,
    };
    if let Some(o) = p.as_object_mut() {
        o.insert(PARAGRAPH_SIDE.into(), json!(other));
    }
}

fn restore_paragraphs(v: &mut Visual, was: &[Value]) {
    let Some(list) = paragraphs(v) else { return };
    for (i, p) in list.iter_mut().enumerate() {
        flip_paragraph(p);
        // left either way: written as it was
        if was.get(i) == Some(&Value::Null)
            && p.get(PARAGRAPH_SIDE).and_then(Value::as_str) == Some("left")
            && let Some(o) = p.as_object_mut()
        {
            o.shift_remove(PARAGRAPH_SIDE);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// A visual, a page, a report
// ---------------------------------------------------------------------------------------------

/// Turns what `v` shows; its record.
fn turn_visual(v: &mut Visual, theme: Option<&Theme>, model: Option<&SemanticModel>) -> Map<String, Value> {
    let mut record = Map::new();
    // a query an edit left behind is written from the fields: turn that one
    if query::derive(v.visual_extra.get("query")) != v.fields {
        match query::effective(v) {
            Some(q) => v.visual_extra.insert("query".into(), q),
            None => v.visual_extra.shift_remove("query"),
        };
        v.fields = query::derive(v.visual_extra.get("query"));
    }
    let settings = turn_settings(v, theme, model);
    if !settings.is_empty() {
        record.insert("s".into(), Value::Array(settings));
    }
    if let Some(how) = turn_sort(v, model) {
        record.insert("o".into(), json!(how));
    }
    let role = v.visual_type.as_deref().and_then(rules::field_role);
    if let Some(role) = role
        && reverse_fields(v, role).is_some()
    {
        record.insert("f".into(), json!(role));
    }
    if let Some(was) = turn_paragraphs(v) {
        record.insert("p".into(), was);
    }
    let texts = turn_texts(v);
    if !texts.is_empty() {
        record.insert("w".into(), json!(texts));
    }
    record
}

/// Turns `v` back by its record.
fn restore_visual(v: &mut Visual, record: &Map<String, Value>) {
    if let Some(done) = record.get("w").and_then(Value::as_str) {
        restore_texts(v, done);
    }
    if let Some(was) = record.get("p").and_then(Value::as_array) {
        restore_paragraphs(v, was);
    }
    if let Some(role) = record.get("f").and_then(Value::as_str)
        && v.visual_type.as_deref().and_then(rules::field_role) == Some(role)
    {
        reverse_fields(v, role);
    }
    if let Some(how) = record.get("o").and_then(Value::as_u64) {
        restore_sort(v, how);
    }
    let settings = record.get("s").and_then(Value::as_array).into_iter().flatten();
    let settings: Vec<&Value> = settings.take(MAX_SETTINGS).collect();
    for s in settings.into_iter().rev() {
        restore(v, s);
    }
}

/// The other side of the page for a visual at `x`.
pub(crate) fn across(page: f64, x: f64, width: f64) -> f64 {
    // a file's numbers, without the tail a subtraction leaves
    let x = ((page - x - width) * 1e6).round() / 1e6;
    if x == 0.0 { 0.0 } else { x }
}

/// In a page's record: its places on a phone are turned too.
const PHONE: &str = "phone";
/// In a visual's record: what its phone layout and the bookmarks keep of it is turned too, the sort of
/// the bookmarks with it (2) or not (1). Files written before 2027-01-01 have neither.
const STATES: &str = "b";

/// What a report keeps of its visuals outside of them ([`crate::turn_state`]).
struct Kept<'a> {
    files: &'a mut [bicraft_report::Resource],
    bookmarks: &'a mut [bicraft_report::NamedDocument],
}

/// Turns the page's visuals that read from right to left, and their places when the page does.
fn turn_page(page: &mut Page, kept: &mut Kept<'_>, theme: Option<&Theme>, model: Option<&SemanticModel>) {
    let culture = model.and_then(|m| m.culture.as_deref());
    let mirrored = crate::direction::page_rtl(page, culture) && page.width.is_finite() && page.width > 0.0;
    let turned: Vec<bool> = page
        .visuals
        .iter()
        .map(|v| v.visual_type.is_some() && crate::direction::visual_rtl(v, page, culture))
        .collect();
    let width = page.width;
    for (v, turned) in page.visuals.iter_mut().zip(turned) {
        crate::turn_state::phone(kept.files, &page.name, v, turned, mirrored);
        let mut record = if turned {
            let sorted = rules::sorted(v, model);
            crate::turn_state::bookmarks(kept.bookmarks, &page.name, v, sorted);
            let mut record = turn_visual(v, theme, model);
            record.insert(STATES.into(), json!(if sorted { 2 } else { 1 }));
            record
        } else {
            Map::new()
        };
        if mirrored {
            record.insert("x".into(), json!(v.position.x));
            v.position.x = across(width, v.position.x, v.position.width);
        }
        if record.is_empty() {
            continue;
        }
        let ids = v.visual_type.is_some().then_some(&mut v.visual_extra);
        keep(Some(&mut v.extra), ids, VISUAL_MARK, record);
    }
    if mirrored {
        // the annotations and the ids' object are both in the page's own properties
        let mut annotations = Properties::new();
        if let Some(a) = page.extra.get("annotations") {
            annotations.insert("annotations".into(), a.clone());
        }
        keep(
            Some(&mut annotations),
            Some(&mut page.extra),
            PAGE_MARK,
            Map::from_iter([(PHONE.to_string(), json!(1))]),
        );
        if let Some(a) = annotations.shift_remove("annotations") {
            page.extra.insert("annotations".into(), a);
        }
    }
}

/// Turns a page read from a file back; whether anything in it was turned.
fn restore_page(page: &mut Page, kept: &mut Kept<'_>) -> bool {
    let mut annotations = Properties::new();
    if let Some(a) = page.extra.get("annotations") {
        annotations.insert("annotations".into(), a.clone());
    }
    let page_record = take(&mut annotations, &mut page.extra, PAGE_MARK);
    let mirrored = page_record.is_some();
    let phone = page_record.is_some_and(|r| r.contains_key(PHONE));
    if mirrored {
        match annotations.shift_remove("annotations") {
            Some(a) => page.extra.insert("annotations".into(), a),
            None => page.extra.shift_remove("annotations"),
        };
    }
    let mut any = mirrored;
    let width = page.width;
    for v in &mut page.visuals {
        let record = take(&mut v.extra, &mut v.visual_extra, VISUAL_MARK);
        any |= record.is_some();
        if let Some(record) = &record {
            restore_visual(v, record);
        }
        let states = record
            .as_ref()
            .and_then(|r| r.get(STATES))
            .and_then(Value::as_u64);
        if let Some(how) = states {
            crate::turn_state::bookmarks(kept.bookmarks, &page.name, v, how == 2);
        }
        crate::turn_state::phone(kept.files, &page.name, v, states.is_some(), phone);
        if mirrored {
            let x = across(width, v.position.x, v.position.width);
            let author = record
                .as_ref()
                .and_then(|r| r.get("x"))
                .and_then(Value::as_f64)
                .filter(|a| (a - x).abs() < SAME_PLACE);
            v.position.x = author.unwrap_or(x);
        }
    }
    any
}

/// The report as its file holds it: turned when the option is on, as it is otherwise.
pub(crate) fn for_file<'a>(r: &'a Report, model: Option<&SemanticModel>) -> Cow<'a, Report> {
    if !on(r) {
        return Cow::Borrowed(r);
    }
    let theme = crate::theme::resolve(r);
    let mut out = r.clone();
    let mut kept = Kept {
        files: &mut out.resources,
        bookmarks: &mut out.bookmarks,
    };
    for page in &mut out.pages {
        turn_page(page, &mut kept, theme.as_ref(), model);
    }
    Cow::Owned(out)
}

/// The author's report, from one read in a file. A file with a turned page or visual has the option
/// on, whatever Desktop did of the report's annotation.
pub(crate) fn from_file(mut r: Report) -> Report {
    let mut any = false;
    let mut kept = Kept {
        files: &mut r.resources,
        bookmarks: &mut r.bookmarks,
    };
    for page in &mut r.pages {
        any |= restore_page(page, &mut kept);
    }
    if any {
        set_on(&mut r, true);
    }
    r
}

/// The author's report in a package.
pub(crate) fn read_package(package: &bicraft_opc::Package) -> Result<Report, bicraft_pbix::Error> {
    bicraft_pbix::read_report(package).map(from_file)
}

/// The author's report in a project.
pub(crate) fn read_project(project: &bicraft_pbip::Project) -> Result<Report, bicraft_pbip::Error> {
    bicraft_pbip::read_report(project).map(from_file)
}

// ---------------------------------------------------------------------------------------------
// The command
// ---------------------------------------------------------------------------------------------

/// `report.turn_for_desktop`: whether the file is written turned, and what Desktop then leaves as it is.
pub(crate) fn report_turn_for_desktop(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["on"])?;
    let wanted = opt_bool(p, "on")?;
    if wanted == Some(true) && crate::convert::source_is_legacy(s) {
        return Err(crate::direction::LEGACY.into());
    }
    let (_, r) = parts(s)?;
    let changed = wanted.is_some_and(|w| w != on(r));
    if let Some(w) = wanted {
        set_on(r, w);
    }
    let now = on(r);
    if changed {
        s.report_dirty = true;
    }
    let mut out = json!({"on": now, "changed": changed});
    let (count, left) = crate::turn_left::of(s);
    out["right_to_left"] = json!(count);
    out["not_turned"] = crate::turn_left::json(&left);
    if let Some(w) = crate::direction::save_warning(s) {
        out["note"] = json!(w);
    }
    Ok(out)
}

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;
