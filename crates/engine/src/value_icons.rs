//! The icons of a visual's values (docs/formats/visual-identity.md, "Icons"): `visual.icons` sets which value
//! has which icon of the Lucide set, by hand or from a column that names them, the rules by the figures, where
//! they stand and how they look; `visual.propose_icons` proposes some from the values' words, in seven
//! languages, and changes nothing. The choice is one text property of the visual (`idIcons.list`), with the
//! drawings of the icons in use and no other, so that the packaged visual draws them in Power BI too.
//!
//! Role: edit report visual

use bicraft_render::identity::{KEYS, applies, checked, object_of};
use bicraft_render::value_icons::{MAX_LIST, MAX_RULES, MAX_VALUES};
use bicraft_report::{FieldBinding, FieldRef, Visual};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::icons::icon_named;
use crate::identity::{kind_of, of_visual, write_lit};
use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::report::{page_at_mut, page_index, parts, report_ref, visual_index};

const SECTION: &str = "icons";
/// The settings besides the list, by the name of their parameter.
const LOOKS: [(&str, &str); 8] = [
    ("place", "place"),
    ("size", "size"),
    ("gap", "gap"),
    ("ink", "ink"),
    ("color", "color"),
    ("disc", "disc"),
    ("disc_color", "discColor"),
    ("repeat", "repeat"),
];
const TESTS: [&str; 5] = ["under", "over", "between", "under_target", "over_target"];
/// What goes with the drawings of the icons, wherever the report goes.
const LICENCE: &str = "Icons: Lucide (https://lucide.dev), ISC licence";
/// Most rows read to list a visual's values.
const MAX_ROWS: usize = 10_000;

/// The visual a command names, one of ours with icons, and its kind.
fn named<'a>(s: &'a Session, p: &Value) -> Result<(usize, &'a Visual, &'static str), String> {
    let r = report_ref(s)?;
    let pi = page_index(r, str_param(p, "page")?)?;
    let page = r.pages.get(pi).ok_or("internal: page index out of range")?;
    let v = page
        .visuals
        .get(visual_index(page, str_param(p, "visual")?)?)
        .ok_or("internal: visual index out of range")?;
    let kind = v.visual_type.as_deref().and_then(kind_of).ok_or_else(|| {
        format!(
            "`{}` is not one of BIcraft's visuals: Power BI's own have no place for an icon beside a value \
             (conditional formatting puts icons in a table's or a matrix's cells)",
            v.name
        )
    })?;
    if !KEYS.iter().any(|k| k.section == SECTION && applies(kind, k)) {
        return Err(format!(
            "`{}` has no value with a name to put an icon beside",
            v.name
        ));
    }
    Ok((pi, v, kind))
}

/// The rows of visual `v` as a table lists them: each column's kind and values.
fn table_of(s: &Session, pi: usize, v: &Visual) -> Result<Vec<(bool, Vec<Value>)>, String> {
    let r = report_ref(s)?;
    let page = r.pages.get(pi).ok_or("internal: page index out of range")?;
    if s.model.is_none() {
        return Err("the session has no model: the visual has no values to read".into());
    }
    if s.conceals(v) {
        return Err(crate::snapshot::CONCEALED.into());
    }
    let data = crate::preview::visual_window(s, r, page, v, (0, MAX_ROWS), None, true);
    if data.get("status").and_then(Value::as_str) == Some("error") {
        let why = data.get("reason").and_then(Value::as_str).unwrap_or("");
        return Err(format!("the visual's values cannot be read: {why}"));
    }
    let list = |k: &str| data.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let rows = list("rows");
    let of = |(i, c): (usize, &Value)| {
        let measure = c.get("kind").and_then(Value::as_str) == Some("measure");
        let cells = rows
            .iter()
            .map(|r| r.get(i).cloned().unwrap_or(Value::Null))
            .collect();
        (measure, cells)
    };
    Ok(list("columns").iter().enumerate().map(of).collect())
}

/// The names among the values of visual `v`, each once, in its order.
fn names_of(s: &Session, pi: usize, v: &Visual) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (measure, cells) in table_of(s, pi, v)? {
        if measure {
            continue;
        }
        for c in cells {
            if let Value::String(t) = c
                && !t.trim().is_empty()
                && seen.insert(t.trim().to_lowercase())
            {
                out.push(t);
            }
        }
    }
    Ok(out)
}

/// `visual.propose_icons {page, visual}`.
pub(crate) fn visual_propose_icons(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual"])?;
    let (pi, v, _) = named(s, p)?;
    let names = names_of(s, pi, v)?;
    let mut icons = Map::new();
    let mut without = Vec::new();
    for n in names.iter().take(MAX_VALUES) {
        match bicraft_lucide::propose(n) {
            Some(i) => {
                icons.insert(n.clone(), json!(i.name));
            }
            None => without.push(n.clone()),
        }
    }
    Ok(json!({
        "visual": v.name,
        "icons": icons,
        "without": without,
        "values": names.len(),
    }))
}

/// `#RRGGBB` or nothing.
fn color_of(v: &Value, at: &str) -> Result<Option<String>, String> {
    match v.get("color") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(c)) => crate::rich::check_color(at, c).map(Some),
        Some(_) => Err(format!("`{at}` must be a colour #RRGGBB")),
    }
}

/// An icon as the list keeps it, given by its name, as `{icon, color?}`, or as `{image}`: one of the images
/// the report keeps (`crate::patterns`, which has checked its name).
pub(crate) fn icon_of(v: &Value, at: &str) -> Result<Value, String> {
    if let Some(x) = v.get("image") {
        let name = x.as_str().filter(|n| !n.trim().is_empty());
        return Ok(json!({"image": name.ok_or_else(|| format!("`{at}.image` must be an image's name"))?}));
    }
    let name = v.as_str().or_else(|| v.get("icon").and_then(Value::as_str));
    let icon = icon_named(name.ok_or_else(|| format!("`{at}` must be an icon's name, or {{icon, color}}"))?)?;
    let mut out = json!({"icon": icon.name});
    if v.is_object()
        && let Some(c) = color_of(v, &format!("{at}.color"))?
    {
        out["color"] = json!(c);
    }
    Ok(out)
}

/// A rule as the list keeps it.
fn rule_of(v: &Value, n: usize) -> Result<Value, String> {
    let at = format!("rules[{n}]");
    let test = v.get("if").and_then(Value::as_str).unwrap_or("");
    if !TESTS.contains(&test) {
        return Err(format!("`{at}.if` is one of {}", TESTS.join(", ")));
    }
    let mut out = icon_of(v, &at)?;
    out["if"] = json!(test);
    let needs: &[&str] = match test {
        "under" | "over" => &["n"],
        "between" => &["n", "to"],
        _ => &[],
    };
    for k in needs {
        let x = v.get(*k).and_then(Value::as_f64).filter(|x| x.is_finite());
        out[*k] = json!(x.ok_or_else(|| format!("`{at}.{k}` must be a number"))?);
    }
    Ok(out)
}

/// The icon each value of visual `v` is given by the column `field`, which holds icons' names: the first
/// of a value that has several; and the names that are no icon.
fn from_column(
    s: &Session,
    pi: usize,
    v: &Visual,
    field: &str,
) -> Result<(Map<String, Value>, Vec<String>), String> {
    let icons = crate::refs::resolve_field(s.model.as_ref(), field)?.field;
    if !matches!(icons, FieldRef::Column { .. }) {
        return Err(format!("`{field}` is not a column"));
    }
    let role = v
        .fields
        .iter()
        .find(|f| matches!(f.field, FieldRef::Column { .. }))
        .map(|f| f.role.clone())
        .ok_or("the visual has no column whose values could have an icon")?;
    let mut with = v.clone();
    // (the names beside the value and nothing else: no measure is asked)
    with.fields
        .retain(|f| f.role == role && matches!(f.field, FieldRef::Column { .. }));
    with.fields.truncate(1);
    with.fields.push(FieldBinding {
        role,
        field: icons,
        ..FieldBinding::default()
    });
    with.visual_type = Some("tableEx".into());
    let l = table_of(s, pi, &with)?;
    let [(_, names), (_, icons)] = l.as_slice() else {
        return Err("the column of icons cannot be read beside the visual's values".into());
    };
    let (mut out, mut unknown) = (Map::new(), Vec::new());
    for (name, icon) in names.iter().zip(icons) {
        let (Some(name), Some(icon)) = (name.as_str(), icon.as_str()) else {
            continue;
        };
        if name.trim().is_empty() || icon.trim().is_empty() || out.contains_key(name) {
            continue;
        }
        match bicraft_lucide::get(icon) {
            Some(i) => {
                out.insert(name.to_string(), json!({"icon": i.name, COLUMN: true}));
            }
            None if unknown.len() < 20 && !unknown.iter().any(|u| u == icon) => {
                unknown.push(icon.chars().take(60).collect());
            }
            None => {}
        }
    }
    Ok((out, unknown))
}

/// The list as the visual keeps it: the choices, with the drawings of the icons they use.
pub(crate) fn with_art(mut list: Map<String, Value>) -> Result<Option<String>, String> {
    list.shift_remove("art");
    list.shift_remove("licence");
    let mut names: Vec<String> = Vec::new();
    let mut add = |v: &Value| {
        if let Some(n) = v.get("icon").and_then(Value::as_str)
            && !names.iter().any(|x| x == n)
        {
            names.push(n.to_string());
        }
    };
    list.get("of")
        .and_then(Value::as_object)
        .into_iter()
        .for_each(|o| o.values().for_each(&mut add));
    for key in ["rules", "marks"] {
        let l = list.get(key).and_then(Value::as_array);
        l.into_iter().flatten().for_each(&mut add);
    }
    list.get("others").into_iter().for_each(&mut add);
    if !["of", "others", "rules", "marks"]
        .iter()
        .any(|k| list.contains_key(*k))
    {
        return Ok(None);
    }
    let mut art = Map::new();
    for n in names {
        let d = icon_named(&n)?
            .outline()
            .ok_or_else(|| format!("the icon `{n}` has no drawing"))?;
        art.insert(n, json!(d));
    }
    if !art.is_empty() {
        list.insert("art".into(), Value::Object(art));
        list.insert("licence".into(), json!(LICENCE));
    }
    let text = Value::Object(list).to_string();
    if text.len() > MAX_LIST {
        return Err(format!(
            "these icons take {} characters, and a visual keeps {MAX_LIST} at most: choose fewer different icons",
            text.len()
        ));
    }
    Ok(Some(text))
}

/// Every icon of a list, its images among them.
pub(crate) fn each(list: &mut Value) -> Vec<&mut Value> {
    let mut out = Vec::new();
    let Some(o) = list.as_object_mut() else {
        return out;
    };
    for (k, x) in o.iter_mut() {
        match (k.as_str(), x) {
            ("of", Value::Object(l)) => out.extend(l.values_mut()),
            ("rules" | "marks", Value::Array(l)) => out.extend(l.iter_mut()),
            ("others", x) => out.push(x),
            _ => {}
        }
    }
    out
}

/// The images the list `text` (`idIcons.list`, or motifs: `crate::motifs`) names.
pub(crate) fn images_of(text: &str) -> std::collections::BTreeSet<String> {
    let mut list: Value = match text {
        "" => Value::Null,
        t => serde_json::from_str(t).unwrap_or_default(),
    };
    each(&mut list)
        .into_iter()
        .filter_map(|x| x.get("image")?.as_str().map(str::to_string))
        .collect()
}

/// The list `text` with its images named as `to` says; `None` when none changes.
pub(crate) fn renamed(text: &str, to: &mut dyn FnMut(&str) -> Option<String>) -> Option<String> {
    let mut list: Value = serde_json::from_str(text).ok()?;
    let mut changed = false;
    for x in each(&mut list) {
        if let Some(new) = x.get("image").and_then(Value::as_str).and_then(&mut *to) {
            x["image"] = json!(new);
            changed = true;
        }
    }
    changed.then(|| list.to_string())
}

/// The key of the list that names the column the icons are read from, and the mark of an icon read there: one
/// chosen by hand has none and stays when the column is read again.
const COLUMN: &str = "column";

/// Whether the icon `x` of a value was read from the column.
fn read_there(x: &Value) -> bool {
    x.get(COLUMN).and_then(Value::as_bool) == Some(true)
}

/// Gives the values the icons their column names now, where the visual keeps one (`visual.icons {column}`), once
/// the data has changed. How many visuals have other icons, and what could not be read.
pub(crate) fn read_again(s: &mut Session) -> (usize, Vec<String>) {
    let (mut changed, mut said) = (0usize, Vec::new());
    let mut all = Vec::new();
    for (pi, p) in s.report.iter().flat_map(|r| r.pages.iter().enumerate()) {
        for (vi, v) in p.visuals.iter().enumerate() {
            let text = v
                .visual_extra
                .get("objects")
                .and_then(|o| own_list(o.get(object_of(SECTION))?));
            let list = text.and_then(|t| serde_json::from_str::<Value>(&t).ok());
            let Some(Value::Object(l)) = list else { continue };
            if let Some(field) = l.get(COLUMN).and_then(Value::as_str).map(str::to_string) {
                all.push((pi, vi, l, field));
            }
        }
    }
    for (pi, vi, mut list, field) in all {
        let Some(v) = s.report.as_ref().and_then(|r| r.pages.get(pi)?.visuals.get(vi)) else {
            continue;
        };
        let name = v.name.clone();
        let before = list.get("of").cloned();
        let text = from_column(s, pi, v, &field).and_then(|(new, _)| {
            let mut of = before
                .as_ref()
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            of.retain(|_, x| !read_there(x));
            for (n, x) in new {
                let same = |a: &str| a.trim().to_lowercase() == n.trim().to_lowercase();
                if of.len() < MAX_VALUES && !of.keys().any(|k| same(k)) {
                    of.insert(n, x);
                }
            }
            if before.as_ref().and_then(Value::as_object) == Some(&of) {
                return Ok(None);
            }
            list.insert("of".into(), Value::Object(of));
            with_art(list)
        });
        let text = match text {
            Ok(None) => continue,
            Ok(Some(t)) => t,
            Err(e) => {
                said.push(format!("the icons of visual `{name}` are those of before: {e}"));
                continue;
            }
        };
        let key = KEYS.iter().find(|k| k.section == SECTION && k.key == "list");
        let v = s
            .report
            .as_mut()
            .and_then(|r| r.pages.get_mut(pi)?.visuals.get_mut(vi));
        if let (Some(k), Some(v)) = (key, v) {
            match set(v, k, Some(Value::String(text))) {
                Ok(()) => changed = changed.saturating_add(1),
                Err(e) => said.push(e),
            }
        }
    }
    if changed > 0 {
        s.report_dirty = true;
    }
    (changed, said)
}

/// The list among the `entries` of a visual's own icons, as written there.
fn own_list(entries: &Value) -> Option<String> {
    let lit = entries
        .as_array()?
        .iter()
        .find_map(|e| e.pointer("/properties/list/expr/Literal/Value")?.as_str())?;
    Some(lit.trim_matches('\'').replace("''", "'"))
}

/// `visual.icons {page, visual, values?, column?, others?, rules?, place?, …, images?, image_data?, clear?}`.
pub(crate) fn visual_icons(s: &mut Session, p: &Value) -> Result<Value, String> {
    crate::patterns::with_images(s, p, set_icons)
}

fn set_icons(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "page",
            "visual",
            "values",
            "column",
            "others",
            "rules",
            "place",
            "size",
            "gap",
            "ink",
            "color",
            "disc",
            "disc_color",
            "repeat",
            "clear",
        ],
    )?;
    let (pi, v, kind) = named(s, p)?;
    let name = v.name.clone();
    let clear = opt_bool(p, "clear")?.unwrap_or(false);
    let theme = crate::theme::resolve(report_ref(s)?);
    let old = of_visual(v, theme.as_ref()).unwrap_or_default();
    let kept = old
        .get(SECTION)
        .and_then(|i| i.get("list"))
        .and_then(Value::as_str)
        .filter(|_| !clear)
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .and_then(|l| l.as_object().cloned())
        .unwrap_or_default();
    let mut list = kept;
    let mut of: Map<String, Value> = list
        .get("of")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    // (a value is told without its case, as in DAX: a second spelling takes the place of the first)
    let put = |of: &mut Map<String, Value>, name: &str, x: Option<Value>| {
        let same = |a: &str| a.trim().to_lowercase() == name.trim().to_lowercase();
        of.retain(|k, _| !same(k));
        if let Some(x) = x {
            of.insert(name.to_string(), x);
        }
    };
    let mut unknown = Vec::new();
    if matches!(p.get("column"), Some(Value::Null)) {
        // the column is let go: the icons stay as they are
        list.shift_remove(COLUMN);
        for x in of.values_mut().filter_map(Value::as_object_mut) {
            x.shift_remove(COLUMN);
        }
    }
    if let Some(field) = opt_str(p, "column")? {
        let (l, not) = from_column(s, pi, v, field)?;
        if l.is_empty() {
            return Err(format!(
                "no value of `{field}` is the name of an icon (icon.search lists them)"
            ));
        }
        unknown = not;
        of.retain(|_, x| !read_there(x));
        list.insert(COLUMN.into(), json!(field));
        for (n, x) in l {
            put(&mut of, &n, Some(x));
        }
    }
    match p.get("values") {
        None | Some(Value::Null) => {}
        Some(Value::Object(o)) => {
            for (n, x) in o {
                let at = format!("values.{}", n.chars().take(60).collect::<String>());
                if n.trim().is_empty() || n.chars().any(char::is_control) {
                    return Err("a value of `values` has no name".into());
                }
                let x = if x.is_null() { None } else { Some(icon_of(x, &at)?) };
                put(&mut of, n, x);
            }
        }
        Some(_) => return Err("`values` must be an object {value: icon | {icon, color} | null}".into()),
    }
    if of.len() > MAX_VALUES {
        return Err(format!("more than {MAX_VALUES} values with an icon of their own"));
    }
    list.shift_remove("of");
    if !of.is_empty() {
        list.insert("of".into(), Value::Object(of));
    }
    if let Some(x) = p.get("others") {
        list.shift_remove("others");
        if !x.is_null() {
            list.insert("others".into(), icon_of(x, "others")?);
        }
    }
    match p.get("rules") {
        None => {}
        Some(Value::Null) => {
            list.shift_remove("rules");
        }
        Some(Value::Array(l)) if l.len() <= MAX_RULES => {
            let rules: Vec<Value> = l
                .iter()
                .enumerate()
                .map(|(i, r)| rule_of(r, i))
                .collect::<Result<_, _>>()?;
            list.shift_remove("rules");
            if !rules.is_empty() {
                list.insert("rules".into(), Value::Array(rules));
            }
        }
        Some(_) => return Err(format!("`rules` must be a list of at most {MAX_RULES} rules")),
    }
    let text = with_art(list.clone())?;
    // the looks that are given, each checked before anything changes
    let mut looks: Vec<(&'static bicraft_render::identity::Key, Option<Value>)> = Vec::new();
    for (param, key) in LOOKS {
        let Some(k) = KEYS.iter().find(|k| k.section == SECTION && k.key == key) else {
            continue;
        };
        match p.get(param) {
            None if !clear => {}
            None | Some(Value::Null) => looks.push((k, None)),
            Some(_) if !applies(kind, k) => {
                return Err(format!("`{param}` has no meaning in this visual"));
            }
            Some(x) => {
                let x = checked(x, k.kind).ok_or_else(|| format!("`{param}` cannot be {x}"))?;
                looks.push((k, Some(x)));
            }
        }
    }
    let b = v.visual_type.as_deref().and_then(crate::builtin_visuals::find);
    if let Some(b) = b {
        crate::builtin_visuals::ensure(s, b)?;
    }
    let (_, r) = parts(s)?;
    let pg = page_at_mut(r, pi)?;
    let at = visual_index(pg, &name)?;
    let v = pg
        .visuals
        .get_mut(at)
        .ok_or("internal: visual index out of range")?;
    let Some(key) = KEYS.iter().find(|k| k.section == SECTION && k.key == "list") else {
        return Err("internal: no setting for the icons".into());
    };
    set(v, key, text.map(Value::String))?;
    for (k, x) in looks {
        set(v, k, x)?;
    }
    s.report_dirty = true;
    for k in ["art", "licence"] {
        list.shift_remove(k);
    }
    Ok(json!({"visual": name, "icons": list, "unknown": unknown}))
}

/// Writes setting `k` of visual `v`, or takes it away.
fn set(v: &mut Visual, k: &bicraft_render::identity::Key, x: Option<Value>) -> Result<(), String> {
    if let Some(x) = x {
        return write_lit(v, k, &x);
    }
    let object = object_of(k.section);
    let Some(objects) = v.visual_extra.get_mut("objects").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    let mut empty = false;
    if let Some(l) = objects.get_mut(&object).and_then(Value::as_array_mut) {
        for e in l.iter_mut() {
            if let Some(props) = e.get_mut("properties").and_then(Value::as_object_mut) {
                props.shift_remove(k.key);
            }
        }
        l.retain(|e| {
            e.get("properties")
                .and_then(Value::as_object)
                .is_none_or(|p| !p.is_empty())
        });
        empty = l.is_empty();
    }
    if empty {
        objects.shift_remove(&object);
    }
    if objects.is_empty() {
        v.visual_extra.shift_remove("objects");
    }
    Ok(())
}
