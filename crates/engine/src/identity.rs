//! Visual identities (docs/formats/visual-identity.md): the settings `bicraft_render::identity`
//! draws, as the properties of BIcraft's visuals (their capabilities, the TypeScript's table and the
//! snapshot), and the `identity.*` commands: six ready ones, those a report keeps under a name, one
//! put in the report's theme so that every visual of ours takes it, the next ones too, and files.
//!
//! Role: edit report visual

use std::path::Path;

use bicraft_render::identity::{self as drawn, KEYS, Key, Kind, RULED, SECTIONS, applies, object_of};
use bicraft_report::{Report, Visual};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::report::{page_at_mut, page_index, parts, report_ref, visual_index};
use crate::theme::Theme;

/// The annotation of a report that keeps its identities: `{current, saved, before, titles}`.
const KEPT: &str = "BIcraft_Identity";
/// The marker and version of an identity's file.
const FILE_KEY: &str = "bicraft_identity";
const FILE_VERSION: u64 = 1;
/// Longest file read.
const MAX_FILE: u64 = 64 * 1024;
/// The same with its images.
const MAX_FILE_IMAGES: u64 = 1024 * 1024;
/// Most identities one report keeps.
const MAX_SAVED: usize = 50;
/// Longest name.
const MAX_NAME: usize = 60;
/// The plain look, which no setting changes.
const PLAIN: &str = "Plain";

// ---------------------------------------------------------------------------------------------
// The settings as properties of the visuals
// ---------------------------------------------------------------------------------------------

/// The settings with a meaning in a visual of kind `kind` (empty: every one).
fn keys_of(kind: &str) -> impl Iterator<Item = &'static Key> {
    let kind = kind.to_string();
    KEYS.iter().filter(move |k| kind.is_empty() || applies(&kind, k))
}

/// Declares the settings among the format `objects` of a visual of kind `kind`.
pub(crate) fn add_objects(objects: &mut Map<String, Value>, kind: &str) {
    for (section, title) in SECTIONS {
        let mut props = Map::new();
        for k in keys_of(kind).filter(|k| k.section == section) {
            let ty = match k.kind {
                Kind::Color => json!({"fill": {"solid": {"color": true}}}),
                Kind::Number(..) => json!({"numeric": true}),
                Kind::Flag => json!({"bool": true}),
                Kind::Text | Kind::List | Kind::Names => json!({"text": true}),
                Kind::Family => json!({"formatting": {"fontFamily": true}}),
                Kind::Choice(l) => json!({"enumeration": l
                    .iter()
                    .map(|(value, name)| json!({"value": value, "displayName": name}))
                    .collect::<Vec<_>>()}),
            };
            props.insert(k.key.into(), json!({"displayName": k.name, "type": ty}));
        }
        if !props.is_empty() {
            objects.insert(
                object_of(section),
                json!({"displayName": title, "properties": props}),
            );
        }
    }
    crate::patterns::add_object(objects);
}

/// The TypeScript's table of the settings of a visual of kind `kind` (`identity_keys.ts`).
pub(crate) fn keys_ts(kind: &str) -> String {
    let mut sections = Map::new();
    let mut names = Map::new();
    for (section, title) in SECTIONS {
        let mut keys = Map::new();
        for k in keys_of(kind).filter(|k| k.section == section) {
            let ty = match k.kind {
                Kind::Color if (section, k.key) == ("accent", "color") && RULED.contains(&kind) => {
                    json!("rule")
                }
                Kind::Color => json!("color"),
                Kind::Number(lo, hi) => json!([lo, hi]),
                Kind::Flag => json!("flag"),
                Kind::Text => json!("text"),
                Kind::List => json!("list"),
                Kind::Names => json!("names"),
                Kind::Family => json!("family"),
                Kind::Choice(l) => json!(l),
            };
            let mut row = json!({"name": k.name, "kind": ty});
            if drawn::earlier(k) {
                row["earlier"] = json!(true);
            }
            keys.insert(k.key.into(), row);
        }
        if !keys.is_empty() {
            sections.insert(section.into(), Value::Object(keys));
            names.insert(section.into(), json!(title));
        }
    }
    format!(
        "// BIcraft's visual runtime: the settings of a visual identity that have a meaning in this visual\n\
         // (written by BIcraft from crates/render/src/identity.rs `KEYS`).\n\
         \"use strict\";\n\n\
         /** What a setting holds: a colour (which a measure's rule may give, row by row), a switch, a text, a family, two bounds, or values with their names. */\n\
         export type Kind = string | number[] | string[][];\n\n\
         export const KEYS: {{ [section: string]: {{ [key: string]: {{ name: string; kind: Kind; earlier?: boolean }} }} }} = {:#};\n\n\
         export const SECTIONS: {{ [section: string]: string }} = {:#};\n",
        Value::Object(sections),
        Value::Object(names)
    )
}

/// The settings of before that one of the drawing's says too, with the object and key of that one (the
/// format pane of Power BI has the same list: `SAID` of `visual_runtime/formatting.ts`).
const SAID: [(&str, &str, &str, &str); 8] = [
    ("style", "rounded", "idBars", "round"),
    ("style", "gradient", "idFills", "kind"),
    ("style", "shadow", "idEdges", "shadow"),
    ("style", "card", "idGround", "corner"),
    ("valueAxis", "gridlineColor", "idGround", "gridColor"),
    ("valueAxis", "gridlineThickness", "idGround", "gridWidth"),
    ("valueAxis", "gridlineStyle", "idGround", "gridStyle"),
    ("valueAxis", "axisColor", "idGround", "axisColor"),
];

/// Whether property `prop` of `object` shows in the format pane only where the report sets it: a setting of
/// the drawing that capabilities `caps` have says the same, or it is the earlier form of others.
pub(crate) fn said(caps: &Value, object: &str, prop: &str) -> bool {
    let has = |o: &str, p: &str| {
        caps.get("objects")
            .and_then(|x| x.get(o)?.get("properties")?.get(p))
            .is_some()
    };
    SAID.iter()
        .any(|(o, p, by, key)| (*o, *p) == (object, prop) && has(by, key))
        || KEYS
            .iter()
            .any(|k| drawn::earlier(k) && object_of(k.section) == object && k.key == prop)
}

/// The kind of one of BIcraft's visuals by its visual type.
pub(crate) fn kind_of(visual_type: &str) -> Option<&'static str> {
    if visual_type.eq_ignore_ascii_case(crate::spec_visual::SPEC_GUID) {
        return Some("spec");
    }
    crate::bvis::def_of_type(visual_type)
        .map(|d| d.kind)
        .or_else(|| crate::chart_pack::def_of_type(visual_type).map(|d| d.kind))
}

/// Whether the format object `name` holds settings of an identity.
pub(crate) fn is_own_object(name: &str) -> bool {
    SECTIONS.iter().any(|(s, _)| object_of(s) == name)
}

/// The identity visual `v` is drawn in: its own settings over the theme's, `{section: {key:
/// value}}`; `None` for another visual or without a setting.
pub(crate) fn of_visual(v: &Visual, theme: Option<&Theme>) -> Option<Value> {
    let kind = kind_of(v.visual_type.as_deref()?)?;
    let mut out = Map::new();
    for (section, _) in SECTIONS {
        let object = object_of(section);
        let mut set = Map::new();
        for (entry, from_theme) in crate::theme::visual_sources(v, theme, &object) {
            for k in keys_of(kind).filter(|k| k.section == section) {
                let given = crate::theme::entry_value(entry, k.key, from_theme, theme);
                if let Some(x) = given.and_then(|x| drawn::checked(&x, k.kind)) {
                    set.insert(k.key.into(), x);
                }
            }
        }
        if !set.is_empty() {
            out.insert(section.into(), Value::Object(set));
        }
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

// ---------------------------------------------------------------------------------------------
// Identities by name
// ---------------------------------------------------------------------------------------------

/// An identity: its name and its settings.
#[derive(Debug, Clone, PartialEq)]
struct Named {
    name: String,
    settings: Value,
}

/// The settings `v` holds, each as it is drawn, and what is not one of them (`fills.colour`), or
/// has a value that cannot be drawn.
fn checked(v: &Value) -> Result<(Value, Vec<String>), String> {
    let o = v
        .as_object()
        .ok_or("an identity's `settings` are an object {section: {key: value}}")?;
    let mut refused = Vec::new();
    let mut out = Map::new();
    for (section, keys) in o {
        let at = |k: &str| format!("{}.{}", clip(section), clip(k));
        let Some(keys) = keys
            .as_object()
            .filter(|_| SECTIONS.iter().any(|(s, _)| s == section))
        else {
            refused.push(clip(section));
            continue;
        };
        let mut set = Map::new();
        for (key, x) in keys {
            let known = KEYS.iter().find(|k| k.section == section && k.key == key);
            match known.and_then(|k| drawn::checked(x, k.kind)) {
                Some(x) => {
                    set.insert(key.clone(), x);
                }
                None => refused.push(at(key)),
            }
        }
        if !set.is_empty() {
            out.insert(section.clone(), Value::Object(set));
        }
    }
    refused.truncate(50);
    Ok((Value::Object(out), refused))
}

fn clip(s: &str) -> String {
    s.chars().take(60).collect()
}

/// A name as it is kept.
fn name_of(s: &str) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > MAX_NAME || s.chars().any(char::is_control) {
        return Err(format!(
            "an identity's name has 1 to {MAX_NAME} characters, without control characters"
        ));
    }
    Ok(s.to_string())
}

/// The identity of a file's text, and what it holds that is not drawn.
fn parse_file(text: &str) -> Result<(Named, Vec<String>), String> {
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("not an identity's file: {e}"))?;
    match v.get(FILE_KEY).and_then(Value::as_u64) {
        Some(FILE_VERSION) => {}
        Some(n) => {
            return Err(format!(
                "an identity's file of version {n}: this BIcraft reads version {FILE_VERSION}"
            ));
        }
        None => return Err(format!("not an identity's file: it has no `{FILE_KEY}`")),
    }
    let name = name_of(v.get("name").and_then(Value::as_str).unwrap_or(""))?;
    let (settings, refused) = checked(v.get("settings").unwrap_or(&Value::Null))?;
    Ok((Named { name, settings }, refused))
}

fn file_text(i: &Named, images: Value) -> Result<String, String> {
    let mut v = json!({FILE_KEY: FILE_VERSION, "name": i.name, "settings": i.settings});
    if !images.is_null() {
        v["images"] = images;
    }
    serde_json::to_string_pretty(&v)
        .map(|t| t + "\n")
        .map_err(|e| format!("cannot write the identity: {e}"))
}

/// The ready identities, the plain look last.
fn ready() -> Vec<Named> {
    let mut out: Vec<Named> = bicraft_visuals::IDENTITIES
        .iter()
        .filter_map(|t| parse_file(t).ok())
        .map(|(i, _)| i)
        .collect();
    out.push(Named {
        name: PLAIN.into(),
        settings: json!({}),
    });
    out
}

/// The settings of the identities the report keeps.
pub(crate) fn kept_settings(r: &Report) -> Vec<Value> {
    saved(&kept(r)).into_iter().map(|i| i.settings).collect()
}

/// What the report keeps of its identities.
fn kept(r: &Report) -> Map<String, Value> {
    crate::turn::annotation(&r.extra, KEPT)
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn keep(r: &mut Report, k: &Map<String, Value>) {
    crate::turn::drop_annotation(&mut r.extra, KEPT, true);
    if !k.is_empty() {
        crate::turn::add_annotation(&mut r.extra, KEPT, &Value::Object(k.clone()).to_string());
    }
}

/// Says the identities of a report by the older settings too ([`said_over`]), where BIcraft did not yet when they were
/// applied (before 0.16.3): that of its theme and those of its visuals. The names of the visuals it changes for.
pub(crate) fn say_all(s: &mut Session) -> Result<Vec<String>, String> {
    let r = report_ref(s)?;
    let theme = crate::theme::resolve(r);
    let mut k = kept(r);
    let noted = |k: &Map<String, Value>, page: &str, name: &str| {
        let said = k.get("said").and_then(Value::as_array);
        said.is_some_and(|l| l.iter().any(|f| f[0] == json!(page) && f[1] == json!(name)))
    };
    let of = |v: &Visual, theme: Option<&Theme>| {
        let b = crate::builtin_visuals::find(v.visual_type.as_deref()?)?;
        let name = String::new();
        let settings = of_visual(v, theme)?;
        Some((b, Named { name, settings }))
    };
    // the report's, as its theme holds it under each of our visuals
    let mut lacking = Vec::new();
    for b in crate::builtin_visuals::VISUALS
        .iter()
        .filter(|_| k.contains_key("current"))
    {
        let bare = Visual {
            visual_type: Some(b.guid.into()),
            ..Visual::default()
        };
        let Some((_, i)) = of(&bare, theme.as_ref()) else {
            continue;
        };
        let own = |(object, prop, x): &(&str, &str, Value)| {
            let of_type = crate::theme::type_entry(theme.as_ref(), b.guid, object);
            *x == BY_ITSELF || of_type.is_some_and(|e| e.get(*prop).is_some())
        };
        if !said_over(b, &i).iter().all(own) {
            lacking.push((b, i));
        }
    }
    let mut names = Vec::new();
    if !lacking.is_empty() {
        let mut steps = Vec::new();
        crate::theme_edit::edit(s, true, |doc, _| {
            for (b, i) in &lacking {
                write_older(doc, b, i, &mut steps);
            }
            Ok(())
        })?;
        let before = k.entry("before").or_insert_with(|| json!([]));
        if let Some(l) = before.as_array_mut() {
            l.extend(steps);
        }
    }
    let (_, r) = parts(s)?;
    let mut said = Vec::new();
    for page in &mut r.pages {
        for v in &mut page.visuals {
            let Some(ty) = v.visual_type.as_deref() else {
                continue;
            };
            let from_theme = lacking.iter().find(|(b, _)| b.guid.eq_ignore_ascii_case(ty));
            let mut what = Vec::new();
            if let Some((b, i)) = from_theme {
                what = said_over(b, i);
                what.retain(|(_, _, x)| *x == BY_ITSELF);
            }
            // (its own identity, whole: what the theme says of the report's would come before it)
            if let Some((b, i)) = of(v, None) {
                what = said_over(b, &i);
            }
            if noted(&k, &page.name, &v.name) {
                what.clear();
            }
            let wrote = say_over(v, what)?;
            if !wrote.is_empty() {
                said.push(json!([page.name, v.name, wrote]));
            }
            if !wrote.is_empty() || from_theme.is_some() {
                names.push(v.name.clone());
            }
        }
    }
    if names.is_empty() && lacking.is_empty() {
        return Ok(names);
    }
    if !said.is_empty() {
        let all = k.entry("said").or_insert_with(|| json!([]));
        if let Some(l) = all.as_array_mut() {
            l.extend(said);
        }
    }
    keep(r, &k);
    s.report_dirty = true;
    Ok(names)
}

/// The identities the report keeps under a name.
fn saved(k: &Map<String, Value>) -> Vec<Named> {
    let Some(l) = k.get("saved").and_then(Value::as_object) else {
        return Vec::new();
    };
    l.iter()
        .take(MAX_SAVED)
        .filter_map(|(name, v)| {
            Some(Named {
                name: name_of(name).ok()?,
                settings: checked(v).ok()?.0,
            })
        })
        .collect()
}

/// The snapshot's `report.identity`: `{current, kept: [name], font?: the names' families}`; `None` for a report without
/// one.
pub(crate) fn report_json(r: &Report) -> Option<Value> {
    let k = kept(r);
    let names: Vec<String> = saved(&k).into_iter().map(|i| i.name).collect();
    let current = k.get("current").filter(|c| c.is_string());
    (current.is_some() || !names.is_empty()).then(|| {
        let mut o = json!({"current": current, "kept": names});
        if let Some(f) = k.get("font").filter(|f| f.is_string()) {
            o["font"] = f.clone();
        }
        o
    })
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The identity called `name`: the report's own first, then the ready ones.
fn find(r: &Report, name: &str) -> Result<Named, String> {
    let mut all = saved(&kept(r));
    all.extend(ready());
    all.iter()
        .find(|i| same_name(&i.name, name))
        .cloned()
        .ok_or_else(|| {
            let names: Vec<&str> = all.iter().map(|i| i.name.as_str()).collect();
            format!("no identity `{}` (one of {})", clip(name), names.join(", "))
        })
}

// ---------------------------------------------------------------------------------------------
// In the report's theme
// ---------------------------------------------------------------------------------------------

/// Sets `path` of `doc` to `x`, noting in `before` what was there.
fn put(doc: &mut Map<String, Value>, path: &[&str], x: Value, before: &mut Vec<Value>) {
    let Some((last, way)) = path.split_last() else {
        return;
    };
    // the first missing step of the way is what a return takes away
    let mut depth = path.len();
    let mut at = &mut *doc;
    for (i, step) in way.iter().enumerate() {
        if !at.get(*step).is_some_and(Value::is_object) {
            depth = depth.min(i.saturating_add(1));
            at.insert((*step).to_string(), json!({}));
        }
        let Some(next) = at.get_mut(*step).and_then(Value::as_object_mut) else {
            return;
        };
        at = next;
    }
    let was = at.insert((*last).to_string(), x);
    let known = depth == path.len();
    before.push(json!([
        path.iter().take(depth).collect::<Vec<_>>(),
        if known {
            was.map_or(json!([]), |w| json!([w]))
        } else {
            json!([])
        }
    ]));
}

/// Puts back what [`put`] noted, the last first.
fn restore(doc: &mut Map<String, Value>, before: &[Value]) {
    for step in before.iter().rev() {
        let path: Vec<&str> = step
            .get(0)
            .and_then(Value::as_array)
            .map(|p| p.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let Some((last, way)) = path.split_last() else {
            continue;
        };
        let at = way.iter().try_fold(&mut *doc, |at, step| {
            at.get_mut(*step).and_then(Value::as_object_mut)
        });
        let Some(at) = at else { continue };
        match step.get(1).and_then(|w| w.get(0)) {
            Some(w) => {
                at.insert((*last).to_string(), w.clone());
            }
            None => {
                at.shift_remove(*last);
            }
        }
    }
}

fn solid(c: &str) -> Value {
    json!({"solid": {"color": c}})
}

/// The settings as the theme's or a visual's plain properties: colours as fills.
fn props_of(settings: &Value, kind: &str, section: &str) -> Map<String, Value> {
    keys_of(kind)
        .filter(|k| k.section == section)
        .filter_map(|k| {
            let x = settings.get(section)?.get(k.key)?;
            let x = match k.kind {
                Kind::Color => solid(x.as_str()?),
                _ => x.clone(),
            };
            Some((k.key.to_string(), x))
        })
        .collect()
}

/// The settings of the ground that are the container's when every visual of the report has the identity.
const OF_CONTAINER: [&str; 5] = ["edgeColor", "edgeWidth", "shadow", "shadowColor", "shadowSize"];

/// The outline and the shadow of the containers in identity `i`, as a report theme writes them: the same for every
/// visual, so that the tiles of a page line up.
fn container(i: &Named) -> Vec<(&'static str, Value)> {
    let get = |k: &str| i.settings.get("ground").and_then(|s| s.get(k));
    let num = |k: &str| get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let text = |k: &str| get(k).and_then(Value::as_str);
    let mut out = Vec::new();
    if num("corner") > 0.0 || num("edgeWidth") > 0.0 {
        let color = text("edgeColor").or(text("color")).unwrap_or("#808080");
        let mut border = json!({"show": true, "color": solid(color), "radius": num("corner")});
        if num("edgeWidth") > 0.0 {
            border["width"] = json!(num("edgeWidth"));
        }
        out.push(("border", border));
    } else if text("color").is_some() {
        out.push(("border", json!({"show": false})));
    }
    if let Some(kind) = text("shadow").filter(|s| *s != "none") {
        let size = get("shadowSize").and_then(Value::as_f64).unwrap_or(8.0).round();
        let color = text("shadowColor").unwrap_or("#101828");
        let mut o = json!({"show": true, "color": solid(color), "position": "Outer", "preset": "Custom", "shadowSpread": 0});
        let own = if kind == "hard" {
            // as far across as down
            json!({"angle": 45, "shadowDistance": (size * std::f64::consts::SQRT_2).round(), "shadowBlur": 0, "transparency": 0})
        } else {
            json!({"angle": 90, "shadowDistance": (size / 3.0).round(), "shadowBlur": size, "transparency": 84})
        };
        if let (Some(o), Value::Object(own)) = (o.as_object_mut(), own) {
            o.extend(own);
        }
        out.push(("dropShadow", o));
    }
    out
}

/// Whether identity `i` put on a whole report gives every visual, BIcraft's and the others, one container.
fn shares_tiles(i: &Named, native: bool) -> bool {
    let ground = i.settings.get("ground");
    native && ground.and_then(|g| g.get("color")).is_some_and(Value::is_string)
}

/// What identity `i` says by the older settings of visual `b` too: `(object, property, value)`, a colour as `#RRGGBB`.
/// Power BI gives our visuals the base theme's general styles as settings of the report, over the identity
/// (the legend at the bottom, grey labels, gridlines; docs/formats/visual-identity.md "Over the base theme"):
/// said in the visual's own name, these win.
fn said_over(
    b: &crate::builtin_visuals::BuiltinVisual,
    i: &Named,
) -> Vec<(&'static str, &'static str, Value)> {
    let has = |object: &str, prop: &str| {
        let o = b
            .objects()
            .and_then(|o| o.get(object)?.get("properties")?.get(prop));
        o.is_some()
    };
    let text = |s: &str, k: &str| i.settings.get(s)?.get(k)?.as_str();
    let ground = text("ground", "color").is_some();
    let mut out = Vec::new();
    if let Some([figures, names, grid]) = drawn::inks(&i.settings) {
        let (values, others) = (
            ground || text("values", "color").is_some(),
            ground || text("names", "color").is_some(),
        );
        // (each as the visual draws it: a bullet and a dumbbell name their rows in the ink of the figures, and the
        // legend of a dumbbell and of a Spec is in that of the names)
        let kind = kind_of(b.guid);
        let rows = matches!(kind, Some("bullet" | "dumbbell"));
        let quiet = matches!(kind, Some("spec" | "dumbbell"));
        let mut ink = |object, strong: bool| {
            if if strong { values } else { others } {
                let c = if strong { &figures } else { &names };
                out.push((object, "labelColor", json!(c)));
            }
        };
        ink("legend", !quiet);
        ink("categoryAxis", rows);
        ink("valueAxis", false);
        if ground || text("ground", "gridColor").is_some() {
            out.push(("valueAxis", "gridlineColor", json!(grid)));
        }
    }
    if let Some(style) = text("ground", "gridStyle") {
        out.push(("valueAxis", "gridlineStyle", json!(style)));
    }
    if text("ground", "grid") == Some("none") {
        out.push(("valueAxis", "gridlineShow", json!(false)));
    }
    // where the visual puts its legend by itself
    let place = match kind_of(b.guid) {
        // (its definition says it)
        Some("spec") => None,
        // (by the room left)
        Some("ring") => Some(BY_ITSELF),
        Some("calendar") => Some("Bottom"),
        _ => Some("Top"),
    };
    if let Some(place) = place.filter(|_| !out.is_empty()) {
        out.push(("legend", "position", json!(place)));
    }
    out.retain(|(object, prop, _)| has(object, prop));
    out
}

/// The value of a [`said_over`] as a visual holds it.
fn said_lit(x: &Value) -> Value {
    match x {
        Value::String(c) if c.starts_with('#') => crate::rich::color_lit(c),
        Value::String(t) => crate::rich::text_lit(t),
        x => crate::rich::bool_lit(x == &json!(true)),
    }
}

/// No place of a legend: the visual puts it by itself. Power BI gives it from a visual, not from a theme (2.161.851.0).
const BY_ITSELF: &str = "Auto";

/// Writes `what` [`said_over`] has in visual `v`, where the visual says nothing itself; what was written, for
/// [`unsaid`].
fn say_over(v: &mut Visual, what: Vec<(&'static str, &'static str, Value)>) -> Result<Vec<Value>, String> {
    let mut wrote = Vec::new();
    for (object, prop, x) in what {
        let list = crate::rich::object_list(v, "objects", object)?;
        let props = crate::rich::plain_props(list)?;
        if !props.contains_key(prop) {
            let lit = said_lit(&x);
            props.insert(prop.into(), lit.clone());
            wrote.push(json!([object, prop, lit]));
        }
    }
    Ok(wrote)
}

/// Takes out of visual `v` what [`say_over`] wrote in it (`said`: `[page, visual, [[object, property, value]]]`), but
/// what was changed since.
fn unsaid(v: &mut Visual, page: &str, said: &[Value]) {
    let Some(objects) = v.visual_extra.get_mut("objects").and_then(Value::as_object_mut) else {
        return;
    };
    let plain = |e: &Value| e.get("selector").is_none_or(Value::is_null);
    let wrote = |f: &Value| f[2].as_array().cloned().unwrap_or_default();
    let there = |objects: &Map<String, Value>, w: &Value| {
        let list = w[0].as_str().and_then(|o| objects.get(o)?.as_array());
        let given = list.and_then(|l| l.iter().find(|e| plain(e)));
        given.and_then(|e| e.get("properties")?.get(w[1].as_str()?)) == Some(&w[2])
    };
    // (a copy of such a visual has another name)
    let whole = |f: &&Value| !wrote(f).is_empty() && wrote(f).iter().all(|w| there(objects, w));
    let named = |f: &&Value| f[0] == json!(page) && f[1] == json!(v.name);
    let Some(f) = said.iter().find(named).or_else(|| said.iter().find(whole)) else {
        return;
    };
    for w in wrote(f) {
        let (Some(object), Some(prop)) = (w[0].as_str(), w[1].as_str()) else {
            continue;
        };
        if !there(objects, &w) {
            continue;
        }
        let Some(list) = objects.get_mut(object).and_then(Value::as_array_mut) else {
            continue;
        };
        for e in list.iter_mut().filter(|e| plain(e)) {
            if let Some(props) = e.get_mut("properties").and_then(Value::as_object_mut) {
                props.shift_remove(prop);
            }
        }
        list.retain(|e| {
            let empty = e
                .get("properties")
                .and_then(Value::as_object)
                .is_some_and(Map::is_empty);
            !(plain(e) && empty)
        });
        if list.is_empty() {
            objects.shift_remove(object);
        }
    }
    if objects.is_empty() {
        v.visual_extra.shift_remove("objects");
    }
}

/// What [`said_over`] has of identity `i`, in the theme `doc` under visual `b`; what the theme says for it stays.
fn write_older(
    doc: &mut Map<String, Value>,
    b: &crate::builtin_visuals::BuiltinVisual,
    i: &Named,
    before: &mut Vec<Value>,
) {
    let mut older: Map<String, Value> = Map::new();
    for (object, prop, x) in said_over(b, i) {
        if x == BY_ITSELF {
            continue;
        }
        let x = match &x {
            Value::String(c) if c.starts_with('#') => solid(c),
            _ => x,
        };
        let props = older.entry(object).or_insert_with(|| json!({}));
        if let Some(props) = props.as_object_mut() {
            props.insert(prop.into(), x);
        }
    }
    for (object, mut props) in older {
        // what the report's theme says for this visual stays
        let path = ["visualStyles", b.guid, "*", object.as_str()];
        let own = path
            .iter()
            .skip(1)
            .try_fold(doc.get("visualStyles"), |at, step| Some(at?.get(*step)));
        let own = own.flatten().and_then(|l| l.get(0)).and_then(Value::as_object);
        if let (Some(own), Some(props)) = (own.cloned(), props.as_object_mut()) {
            props.extend(own);
        }
        put(doc, &path, json!([props]), before);
    }
}

/// Writes identity `i` in the theme `doc`: its settings under each of BIcraft's visuals, by the
/// `visualStyles` a report theme gives custom visuals, and for the others what the theme format has:
/// the data colours, the ground, the fonts and colours of the texts.
fn write(doc: &mut Map<String, Value>, i: &Named, native: bool, before: &mut Vec<Value>) {
    let get = |s: &str, k: &str| i.settings.get(s).and_then(|s| s.get(k));
    let text = |s: &str, k: &str| get(s, k).and_then(Value::as_str);
    let ground = text("ground", "color");
    let back = ground.map(|c| json!([{"show": true, "color": solid(c), "transparency": 0}]));
    let some = |k: &str| get("ground", k).and_then(Value::as_f64).unwrap_or(0.0) > 0.0;
    let cast = text("ground", "shadow").filter(|s| *s != "none");
    // one container for every visual; else ours draws a card of its own, on the page
    let shared = shares_tiles(i, native);
    let card = !shared && (some("corner") || cast.is_some());
    let frame = container(i);
    let own_title = get("title", "show") == Some(&json!(true));
    let mut title = Map::new();
    if let Some(f) = text("title", "family") {
        title.insert("fontFamily".into(), json!(f));
    }
    if let Some(c) = text("title", "color") {
        title.insert("fontColor".into(), solid(c));
    }
    for b in crate::builtin_visuals::VISUALS {
        let Some(kind) = kind_of(b.guid) else { continue };
        for (section, _) in SECTIONS {
            let mut props = props_of(&i.settings, kind, section);
            if shared && section == "ground" {
                props.retain(|k, _| !OF_CONTAINER.contains(&k.as_str()));
            }
            if !props.is_empty() {
                let object = object_of(section);
                put(
                    doc,
                    &["visualStyles", b.guid, "*", &object],
                    json!([props]),
                    before,
                );
            }
        }
        write_older(doc, b, i, before);
        if let Some(back) = &back {
            let own = if card {
                json!([{"show": false}])
            } else {
                back.clone()
            };
            put(doc, &["visualStyles", b.guid, "*", "background"], own, before);
        }
        if back.is_some() {
            // it keeps its own margin, inside the outline
            let edge = get("ground", "edgeWidth").and_then(Value::as_f64);
            let edge = edge.filter(|_| shared).unwrap_or(0.0);
            put(
                doc,
                &["visualStyles", b.guid, "*", "padding"],
                json!([{"top": edge, "bottom": edge, "left": edge, "right": edge}]),
                before,
            );
        }
        if own_title {
            // the visual draws its own
            put(
                doc,
                &["visualStyles", b.guid, "*", "title"],
                json!([{"show": false}]),
                before,
            );
        }
    }
    if !native {
        return;
    }
    let mut colors: Vec<Value> = doc
        .get("dataColors")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut set = false;
    for (n, key) in drawn::COLORS.iter().enumerate() {
        if let Some(c) = text("fills", key) {
            set = true;
            match colors.get_mut(n) {
                Some(x) => *x = json!(c),
                None => colors.push(json!(c)),
            }
        }
    }
    if set {
        put(doc, &["dataColors"], json!(colors), before);
    }
    if let Some(back) = back {
        put(doc, &["visualStyles", "*", "*", "background"], back, before);
    }
    // the texts the classes below do not name: legends, axes, subtitles
    if let Some(c) = text("names", "color") {
        for key in ["foreground", "foregroundNeutralSecondary"] {
            put(doc, &[key], json!(c), before);
        }
    }
    for (object, x) in &frame {
        put(doc, &["visualStyles", "*", "*", object], json!([x]), before);
        for b in crate::builtin_visuals::VISUALS {
            let own = if shared { x.clone() } else { json!({"show": false}) };
            put(doc, &["visualStyles", b.guid, "*", object], json!([own]), before);
        }
    }
    if let Some(c) = text("ground", "page") {
        put(
            doc,
            &["visualStyles", "page", "*", "background"],
            json!([{"color": solid(c), "transparency": 0}]),
            before,
        );
    }
    // the title and the legend of each, the ring and its texts
    for (key, from) in [("bold", "weight"), ("fontSize", "size")] {
        let Some(n) = get("title", from).and_then(Value::as_f64) else {
            continue;
        };
        // (their size in points; a poster's would leave no room for the drawing)
        let x = if key == "bold" {
            json!(n >= 600.0)
        } else {
            json!((n * 0.75).round().clamp(8.0, 16.0))
        };
        title.insert(key.into(), x);
    }
    let mut legend = Map::new();
    if let Some(c) = text("names", "color") {
        legend.insert("labelColor".into(), solid(c));
    }
    if let Some(f) = text("names", "family") {
        legend.insert("fontFamily".into(), json!(f));
    }
    if !legend.is_empty() {
        let mut sub = Map::new();
        for (key, from) in [("fontColor", "labelColor"), ("fontFamily", "fontFamily")] {
            if let Some(x) = legend.get(from) {
                sub.insert(key.into(), x.clone());
            }
        }
        put(
            doc,
            &["visualStyles", "*", "*", "legend"],
            json!([legend]),
            before,
        );
        put(doc, &["visualStyles", "*", "*", "subTitle"], json!([sub]), before);
    }
    if ground.is_some() {
        let ring = json!([{"innerRadiusRatio": 50}]);
        put(doc, &["visualStyles", "donutChart", "*", "slices"], ring, before);
    }
    if !title.is_empty() {
        put(doc, &["visualStyles", "*", "*", "title"], json!([title]), before);
    }
    for (class, section) in [("title", "title"), ("label", "names"), ("callout", "values")] {
        for (key, setting) in [("fontFace", "family"), ("color", "color")] {
            if let Some(x) = text(section, setting) {
                put(doc, &["textClasses", class, key], json!(x), before);
            }
        }
    }
}

/// The settings a visual holds itself, gone.
fn clear_visual(v: &mut Visual) -> bool {
    let Some(objects) = v.visual_extra.get_mut("objects").and_then(Value::as_object_mut) else {
        return false;
    };
    let before = objects.len();
    // (the icons are of the visual's values, not of its style)
    objects.retain(|name, _| {
        !SECTIONS
            .iter()
            .any(|(s, _)| *s != "icons" && object_of(s) == *name)
    });
    let changed = objects.len() != before;
    if objects.is_empty() {
        v.visual_extra.shift_remove("objects");
    }
    changed
}

/// Writes setting `k` of visual `v` itself.
pub(crate) fn write_lit(v: &mut Visual, k: &Key, x: &Value) -> Result<(), String> {
    let lit = match (k.kind, x) {
        (Kind::Color, Value::String(c)) => crate::rich::color_lit(c),
        (_, Value::String(t)) => crate::rich::text_lit(t),
        (_, Value::Bool(b)) => crate::rich::bool_lit(*b),
        (_, x) => crate::rich::num_lit(x.as_f64().unwrap_or(0.0)),
    };
    let list = crate::rich::object_list(v, "objects", &object_of(k.section))?;
    crate::rich::plain_props(list)?.insert(k.key.into(), lit);
    Ok(())
}

/// Writes the settings `i` in visual `v` itself.
fn write_visual(v: &mut Visual, kind: &str, i: &Named) -> Result<(), String> {
    for (section, _) in SECTIONS {
        for k in keys_of(kind).filter(|k| k.section == section) {
            let Some(x) = i.settings.get(section).and_then(|s| s.get(k.key)) else {
                continue;
            };
            write_lit(v, k, x)?;
        }
    }
    Ok(())
}

/// The objects of a container that an identity writes, but its title.
const TILE: [&str; 4] = ["background", "border", "dropShadow", "padding"];

/// What the container of visual `v` says itself of [`TILE`].
fn tile_of(v: &Visual) -> Value {
    let all = v.visual_extra.get("visualContainerObjects");
    let held = |k: &&str| Some(((*k).to_string(), all?.get(*k)?.clone()));
    Value::Object(TILE.iter().filter_map(held).collect())
}

/// Gives the container of `v` the objects `tile` has of [`TILE`], and no other of them.
fn set_tile(v: &mut Visual, tile: &Value) {
    let all = v.visual_extra.entry("visualContainerObjects");
    let all = all.or_insert_with(|| json!({}));
    let Some(o) = all.as_object_mut() else { return };
    o.retain(|k, _| !TILE.contains(&k.as_str()));
    for (k, x) in tile.as_object().into_iter().flatten() {
        o.insert(k.clone(), x.clone());
    }
    if o.is_empty() {
        v.visual_extra.shift_remove("visualContainerObjects");
    }
}

/// Visual `v` draws the card of identity `i` itself: the container that the report's identity gives the others is not
/// drawn round it.
fn without_tile(v: &mut Visual, i: &Named) -> Result<(), String> {
    use crate::rich::{bool_lit, color_lit, num_lit};
    let get = |k: &str| i.settings.get("ground").and_then(|g| g.get(k));
    let card = get("corner").and_then(Value::as_f64).unwrap_or(0.0) > 0.0
        || get("shadow").and_then(Value::as_str).is_some_and(|s| s != "none");
    set_tile(v, &json!({}));
    for object in TILE {
        let list = crate::rich::object_list(v, "visualContainerObjects", object)?;
        let props = crate::rich::plain_props(list)?;
        match (object, get("color").and_then(Value::as_str)) {
            ("padding", _) => {
                for side in ["top", "bottom", "left", "right"] {
                    props.insert(side.into(), num_lit(0.0));
                }
            }
            ("background", Some(c)) if !card => {
                props.insert("show".into(), bool_lit(true));
                props.insert("color".into(), color_lit(c));
                props.insert("transparency".into(), num_lit(0.0));
            }
            _ => {
                props.insert("show".into(), bool_lit(false));
            }
        }
    }
    Ok(())
}

/// The container of `v`, visual of `page`, as it was before an identity of its own ([`without_tile`]), from `framed`:
/// `[page, visual, before, written]` of each. One changed since by hand stays as it is.
fn tile_back(v: &mut Visual, page: &str, framed: &[Value]) {
    let now = tile_of(v);
    let named = |f: &&Value| f[0] == json!(page) && f[1] == json!(v.name);
    // (a copy of such a visual has its container under another name)
    let at = framed.iter().find(named).filter(|f| f[3] == now);
    if let Some(f) = at.or_else(|| framed.iter().find(|f| f[3] == now)) {
        set_tile(v, &f[2]);
    }
}

/// What the container's title of visual `v` says itself: whether it is shown and its text.
struct OwnTitle {
    show: Option<bool>,
    /// `Err`: a text a measure gives.
    text: Option<Result<String, ()>>,
}

fn own_title(v: &Visual) -> OwnTitle {
    use crate::visual_props::{Lit, parse_lit};
    let props = v
        .visual_extra
        .get("visualContainerObjects")
        .and_then(|o| o.get("title"))
        .and_then(Value::as_array)
        .and_then(|l| l.iter().find(|e| e.get("selector").is_none_or(Value::is_null)))
        .and_then(|e| e.get("properties"));
    let lit = |k: &str| {
        let x = props?.get(k)?;
        let t = x
            .get("expr")
            .and_then(|e| e.get("Literal"))
            .and_then(|l| l.get("Value"))
            .and_then(Value::as_str);
        Some(t.map(parse_lit))
    };
    OwnTitle {
        show: match lit("show") {
            Some(Some(Lit::Bool(b))) => Some(b),
            _ => None,
        },
        text: lit("text").map(|t| match t {
            Some(Lit::Text(t)) => Ok(t),
            _ => Err(()),
        }),
    }
}

fn set_title(v: &mut Visual, show: Option<bool>) -> Result<(), String> {
    let list = crate::rich::object_list(v, "visualContainerObjects", "title")?;
    let props = crate::rich::plain_props(list)?;
    match show {
        Some(b) => {
            props.insert("show".into(), crate::rich::bool_lit(b));
        }
        None => {
            props.shift_remove("show");
        }
    }
    Ok(())
}

/// Moves the title a visual gives itself into the drawing, or leaves it where it is when a measure
/// writes it; whether the container's title was hidden for it (`show` before).
fn move_title(v: &mut Visual) -> Result<Option<Option<bool>>, String> {
    let t = own_title(v);
    let put = |v: &mut Visual, key: &str, lit: Value| -> Result<(), String> {
        let list = crate::rich::object_list(v, "objects", &object_of("title"))?;
        crate::rich::plain_props(list)?.insert(key.into(), lit);
        Ok(())
    };
    match (&t.show, t.text) {
        // no title at all: none is drawn
        (Some(false), _) => {
            put(v, "show", crate::rich::bool_lit(false))?;
            Ok(None)
        }
        (_, Some(Err(()))) => {
            put(v, "show", crate::rich::bool_lit(false))?;
            set_title(v, Some(true))?;
            Ok(Some(t.show))
        }
        (_, Some(Ok(text))) if !text.trim().is_empty() => {
            let text: String = text.chars().filter(|c| !c.is_control()).take(200).collect();
            put(v, "text", crate::rich::text_lit(&text))?;
            set_title(v, Some(false))?;
            Ok(Some(t.show))
        }
        (Some(true), _) => {
            set_title(v, Some(false))?;
            Ok(Some(t.show))
        }
        _ => Ok(None),
    }
}

/// What the report keeps of the titles that drawings took from their containers: `[page, visual, show]` of each, `show`
/// being what the container said before.
fn titles_of(k: &Map<String, Value>) -> Vec<Value> {
    k.get("titles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Whether the drawing of visual `v` has a title by the visual's own settings, whatever the theme says.
fn titled_itself(v: &Visual) -> bool {
    let given = |x: &Value| {
        let p = x.get("properties");
        let has = |k: &str| p.and_then(|p| p.get(k)).is_some();
        let off = p.and_then(|p| p.get("show")) == Some(&crate::rich::bool_lit(false));
        (has("show") || has("text")) && !off
    };
    v.visual_extra
        .get("objects")
        .and_then(|o| o.get(object_of("title")))
        .and_then(Value::as_array)
        .is_some_and(|l| l.iter().any(given))
}

/// The container's title of `v`, visual of `page`, as it was before its drawing took it, from `titles`
/// ([`titles_of`]), which forgets it. One switched since by hand stays as it is. `itself`: the drawing had a title by the
/// visual's own settings; then a hidden title that nothing is kept of (a copy of the visual, a report made before 0.16.3)
/// follows the report again.
fn title_back(v: &mut Visual, page: &str, titles: &mut Vec<Value>, itself: bool) -> Result<(), String> {
    let now = own_title(v);
    let written = match now.text {
        Some(Err(())) => Some(true),
        _ => Some(false),
    };
    let at = titles
        .iter()
        .position(|t| t[0] == json!(page) && t[1] == json!(v.name));
    let before = at.map(|at| titles.remove(at));
    if now.show != written {
        return Ok(());
    }
    match before {
        Some(t) => set_title(v, t[2].as_bool()),
        None if itself && written == Some(false) => set_title(v, None),
        None => Ok(()),
    }
}

/// The drawing's own title was switched to `on` in visual `v` alone: the container's goes, with its text into
/// the drawing ([`title_back`] gives it back). Whether it went.
fn switch_title(v: &mut Visual, on: bool) -> Result<bool, String> {
    if !on {
        return Ok(false);
    }
    match own_title(v).text {
        // a text a measure writes stays the container's
        Some(Err(())) => return Ok(false),
        Some(Ok(text)) if !text.trim().is_empty() => {
            let text: String = text.chars().filter(|c| !c.is_control()).take(200).collect();
            let list = crate::rich::object_list(v, "objects", &object_of("title"))?;
            let props = crate::rich::plain_props(list)?;
            if !props.contains_key("text") {
                props.insert("text".into(), crate::rich::text_lit(&text));
            }
        }
        _ => {}
    }
    set_title(v, Some(false))?;
    Ok(true)
}

/// The settings of the drawing among the `objects` of a `visual.format`: (property of the title's switch, its value).
fn formats(p: &Value) -> (bool, Option<bool>) {
    let list = p.get("objects").and_then(Value::as_array);
    let of = |i: &Value, k: &str| i.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut found = (false, None);
    for i in list.into_iter().flatten() {
        let object = of(i, "object");
        if SECTIONS.iter().any(|(s, _)| object_of(s) == object) {
            found.0 = true;
            if object == object_of("title") && of(i, "property") == "show" {
                found.1 = Some(i.get("value") == Some(&json!(true)));
            }
        }
    }
    found
}

/// `visual.format` with a setting of the drawing on one of our visuals: its package is brought to the
/// version that draws it, and one title is drawn.
pub(crate) fn format(
    s: &mut Session,
    p: &Value,
    run: impl FnOnce(&mut Session, &Value) -> Result<Value, String>,
) -> Result<Value, String> {
    let (drawing, title) = formats(p);
    if !drawing {
        return run(s, p);
    }
    let (page, visual) = (str_param(p, "page")?, str_param(p, "visual")?);
    let r = report_ref(s)?;
    let pi = page_index(r, page)?;
    let pg = r.pages.get(pi).ok_or("internal: page index out of range")?;
    let v = pg
        .visuals
        .get(visual_index(pg, visual)?)
        .ok_or("internal: visual index out of range")?;
    let itself = titled_itself(v);
    if let Some(b) = v
        .visual_type
        .as_deref()
        .filter(|t| kind_of(t).is_some())
        .and_then(crate::builtin_visuals::find)
    {
        crate::builtin_visuals::ensure(s, b)?;
    } else {
        return run(s, p);
    }
    let out = run(s, p)?;
    if let Some(on) = title {
        let (_, r) = parts(s)?;
        let mut k = kept(r);
        let was = titles_of(&k);
        let mut titles = was.clone();
        let pg = page_at_mut(r, pi)?;
        let at = visual_index(pg, visual)?;
        let page = pg.name.clone();
        let v = pg
            .visuals
            .get_mut(at)
            .ok_or("internal: visual index out of range")?;
        title_back(v, &page, &mut titles, itself)?;
        let show = own_title(v).show;
        if switch_title(v, on)? {
            titles.push(json!([page, v.name, show]));
        }
        if titles != was {
            k.shift_remove("titles");
            if !titles.is_empty() {
                k.insert("titles".into(), json!(titles));
            }
            keep(r, &k);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// The commands
// ---------------------------------------------------------------------------------------------

fn listed(i: &Named, from: &str) -> Value {
    json!({"name": i.name, "from": from, "settings": i.settings})
}

/// `identity.list {}`.
pub(crate) fn identity_list(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    let k = kept(report_ref(s)?);
    let mut all: Vec<Value> = saved(&k).iter().map(|i| listed(i, "report")).collect();
    all.extend(ready().iter().map(|i| listed(i, "BIcraft")));
    let images = crate::patterns::list(report_ref(s)?);
    let keys: Vec<Value> = KEYS
        .iter()
        .map(|k| {
            let mut o = json!({"setting": format!("{}.{}", k.section, k.key), "name": k.name});
            match k.kind {
                Kind::Color => o["value"] = json!("#RRGGBB"),
                Kind::Number(lo, hi) => o["value"] = json!([lo, hi]),
                Kind::Flag => o["value"] = json!("true or false"),
                Kind::Text | Kind::Family => o["value"] = json!("text"),
                Kind::Names => o["value"] = json!("a color for each name: North = #D9820B; South = #117568"),
                Kind::List if k.section == "icons" => {
                    o["value"] = json!("the icons of the values (visual.icons writes them)");
                }
                Kind::List => {
                    o["value"] = json!("an icon's name, {image: name}, a list of up to 4 (one for each color in order) or {marks, of: {value: icon}}");
                }
                Kind::Choice(l) => o["value"] = json!(l.iter().map(|(v, _)| *v).collect::<Vec<_>>()),
            }
            o
        })
        .collect();
    Ok(json!({"current": k.get("current"), "identities": all, "settings": keys, "images": images}))
}

/// The identity a command names: `name`, or `settings` under an optional name.
fn given(s: &Session, p: &Value) -> Result<Named, String> {
    let name = opt_str(p, "name")?.map(str::trim).filter(|n| !n.is_empty());
    match p.get("settings").filter(|v| !v.is_null()) {
        Some(v) => {
            let v = match v {
                Value::String(t) => &serde_json::from_str(t).map_err(|e| format!("`settings`: {e}"))?,
                v => v,
            };
            let (settings, refused) = checked(v)?;
            if !refused.is_empty() {
                return Err(format!(
                    "`settings`: not a setting of an identity, or not a value it takes: {} (identity.list names them)",
                    refused.join(", ")
                ));
            }
            Ok(Named {
                name: name_of(name.unwrap_or("Custom"))?,
                settings,
            })
        }
        None => find(
            report_ref(s)?,
            name.ok_or("missing parameter `name`: an identity of identity.list (or `settings`)")?,
        ),
    }
}

/// The fonts identity `i` asks first and this machine lacks, each with the one drawn instead.
fn fonts_missing(i: &Named) -> Vec<Value> {
    let fonts = bicraft_render::FontBook::with(Vec::new(), true);
    let mut out: Vec<Value> = Vec::new();
    for section in ["title", "values", "names"] {
        let Some(list) = i
            .settings
            .get(section)
            .and_then(|s| s.get("family"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        if let Some((asked, drawn)) = fonts.stand_in(list)
            && !out.iter().any(|x| x["font"] == json!(asked))
        {
            out.push(json!({"font": asked, "drawn_with": drawn}));
        }
    }
    out
}

/// `identity.apply {name? | settings?, page?, visual?, others?}`.
pub(crate) fn identity_apply(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "settings",
            "page",
            "visual",
            "others",
            "images",
            "image_data",
        ],
    )?;
    crate::patterns::with_images(s, p, apply)
}

fn apply(s: &mut Session, p: &Value) -> Result<Value, String> {
    let i = given(s, p)?;
    let others = opt_bool(p, "others")?.unwrap_or(true);
    let missing = fonts_missing(&i);
    if let Some(visual) = opt_str(p, "visual")? {
        let page = str_param(p, "page")?;
        return apply_to_one(s, page, visual, &i, missing);
    }
    if p.get("page").is_some_and(|v| !v.is_null()) {
        return Err("`page` goes with `visual`: without them the whole report takes the identity".into());
    }
    // the packages first: what can be refused is before the report changes
    let r = report_ref(s)?;
    let used: Vec<_> = crate::builtin_visuals::VISUALS
        .iter()
        .filter(|b| {
            let of = |v: &Visual| {
                v.visual_type
                    .as_deref()
                    .is_some_and(|t| t.eq_ignore_ascii_case(b.guid))
            };
            r.pages.iter().any(|p| p.visuals.iter().any(of))
        })
        .collect();
    let mut k = kept(r);
    let mut updated = Vec::new();
    if i.name != PLAIN {
        for b in used {
            if crate::builtin_visuals::ensure(s, b)? {
                updated.push(b.display_name);
            }
        }
    }
    let before = k.shift_remove("before");
    let created = k.shift_remove("created") == Some(json!(true));
    let had = crate::theme_edit::has_custom(report_ref(s)?);
    let old: Vec<Value> = before
        .as_ref()
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let plain = i.settings.as_object().is_none_or(Map::is_empty);
    let mut steps = Vec::new();
    let mut warnings = Value::Null;
    if plain && created && had && crate::patterns::held(report_ref(s)?).is_empty() {
        crate::theme_edit::theme_remove(s, &json!({}))?;
    } else if !(plain && old.is_empty()) {
        let out = crate::theme_edit::edit(s, true, |doc, _| {
            crate::patterns::keeping(doc, |doc| restore(doc, &old));
            write(doc, &i, others, &mut steps);
            Ok(())
        })?;
        warnings = out["warnings"].clone();
    }
    let titled = i.settings.get("title").and_then(|t| t.get("show")) == Some(&json!(true));
    let (_, r) = parts(s)?;
    let mut was = titles_of(&k);
    k.shift_remove("titles");
    let said = k.shift_remove("said");
    let said = said.as_ref().and_then(Value::as_array);
    let said = said.map_or(&[][..], Vec::as_slice);
    let framed = k.shift_remove("framed");
    let framed = framed.as_ref().and_then(Value::as_array);
    let framed = framed.map_or(&[][..], Vec::as_slice);
    let mut visuals = 0usize;
    let mut titles = Vec::new();
    let mut says = Vec::new();
    for page in &mut r.pages {
        for v in &mut page.visuals {
            if v.visual_type.as_deref().and_then(kind_of).is_none() {
                continue;
            }
            visuals = visuals.saturating_add(1);
            let itself = titled_itself(v);
            clear_visual(v);
            unsaid(v, &page.name, said);
            let b = v.visual_type.as_deref().and_then(crate::builtin_visuals::find);
            if let Some(b) = b {
                // (the rest is in the theme)
                let mut what = said_over(b, &i);
                what.retain(|(_, _, x)| *x == BY_ITSELF);
                let wrote = say_over(v, what)?;
                if !wrote.is_empty() {
                    says.push(json!([page.name, v.name, wrote]));
                }
            }
            tile_back(v, &page.name, framed);
            title_back(v, &page.name, &mut was, itself)?;
            if titled && let Some(show) = move_title(v)? {
                titles.push(json!([page.name, v.name, show]));
            }
        }
    }
    for key in ["current", "font", "tiles"] {
        k.shift_remove(key);
    }
    if !plain {
        k.insert("current".into(), json!(i.name));
        let family = i.settings.get("names").and_then(|n| n.get("family"));
        if let Some(f) = family.filter(|_| others) {
            k.insert("font".into(), f.clone());
        }
        if shares_tiles(&i, others) {
            k.insert("tiles".into(), json!(true));
        }
        k.insert("before".into(), json!(steps));
        if created || !had {
            k.insert("created".into(), json!(true));
        }
        if !titles.is_empty() {
            k.insert("titles".into(), json!(titles));
        }
        if !says.is_empty() {
            k.insert("said".into(), json!(says));
        }
    }
    keep(r, &k);
    s.report_dirty = true;
    Ok(json!({
        "identity": i.name,
        "visuals": visuals,
        "updated": updated,
        "fonts_missing": missing,
        "warnings": warnings.as_array().cloned().unwrap_or_default(),
    }))
}

fn apply_to_one(
    s: &mut Session,
    page: &str,
    visual: &str,
    i: &Named,
    missing: Vec<Value>,
) -> Result<Value, String> {
    let r = report_ref(s)?;
    let pi = page_index(r, page)?;
    let pg = r.pages.get(pi).ok_or("internal: page index out of range")?;
    let v = pg
        .visuals
        .get(visual_index(pg, visual)?)
        .ok_or("internal: visual index out of range")?;
    let kind = v.visual_type.as_deref().and_then(kind_of).ok_or_else(|| {
        format!(
            "`{}` is not one of BIcraft's visuals: the others take what a report theme gives them (identity.apply without `visual`)",
            v.name
        )
    })?;
    let b = v
        .visual_type
        .as_deref()
        .and_then(crate::builtin_visuals::find)
        .ok_or("internal: the visual is not registered")?;
    let updated = crate::builtin_visuals::ensure(s, b)?;
    // (the report's own identity may give the drawing a title, where this one says nothing of it)
    let theme = crate::theme::resolve(report_ref(s)?);
    let (_, r) = parts(s)?;
    let mut k = kept(r);
    let was = titles_of(&k);
    let mut titles = was.clone();
    let pg = page_at_mut(r, pi)?;
    let at = visual_index(pg, visual)?;
    let page = pg.name.clone();
    let v = pg
        .visuals
        .get_mut(at)
        .ok_or("internal: visual index out of range")?;
    let itself = titled_itself(v);
    clear_visual(v);
    let noted = k.shift_remove("said");
    let mut said = noted
        .as_ref()
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    unsaid(v, &page, &said);
    said.retain(|f| f[0] != json!(page) || f[1] != json!(v.name));
    let wrote = say_over(v, said_over(b, i))?;
    if !wrote.is_empty() {
        said.push(json!([page, v.name, wrote]));
    }
    title_back(v, &page, &mut titles, itself)?;
    let list = k.shift_remove("framed");
    let mut framed = list
        .as_ref()
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    tile_back(v, &page, &framed);
    framed.retain(|f| f[0] != json!(page) || f[1] != json!(v.name));
    write_visual(v, kind, i)?;
    let ground = i.settings.get("ground").and_then(Value::as_object);
    if k.get("tiles") == Some(&json!(true)) && ground.is_some_and(|g| !g.is_empty()) {
        let before = tile_of(v);
        without_tile(v, i)?;
        framed.push(json!([page, v.name, before, tile_of(v)]));
    }
    let show = own_title(v).show;
    let asked = i.settings.get("title").and_then(|t| t.get("show"));
    let taken = if asked == Some(&json!(true)) {
        switch_title(v, true)?
    } else {
        asked.is_none()
            && of_visual(v, theme.as_ref()).is_some_and(|d| d["title"]["show"] == json!(true))
            && move_title(v)?.is_some()
    };
    if taken {
        titles.push(json!([page, v.name, show]));
    }
    k.shift_remove("titles");
    if !titles.is_empty() {
        k.insert("titles".into(), json!(titles));
    }
    if !framed.is_empty() {
        k.insert("framed".into(), json!(framed));
    }
    if !said.is_empty() {
        k.insert("said".into(), json!(said));
    }
    if list.is_some() || noted.is_some() || !framed.is_empty() || !said.is_empty() || titles != was {
        keep(r, &k);
    }
    s.report_dirty = true;
    Ok(json!({
        "identity": i.name,
        "visuals": 1,
        "updated": if updated { vec![b.display_name] } else { Vec::new() },
        "fonts_missing": missing,
        "warnings": [],
    }))
}

/// `identity.save {name, settings? | page?, visual?}`.
pub(crate) fn identity_save(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "settings", "page", "visual"])?;
    let name = name_of(str_param(p, "name")?)?;
    if ready().iter().any(|i| same_name(&i.name, &name)) {
        return Err(format!(
            "`{name}` is the name of a ready identity: choose another"
        ));
    }
    let settings = if p.get("settings").is_some_and(|v| !v.is_null()) {
        given(s, p)?.settings
    } else if let Some(visual) = opt_str(p, "visual")? {
        let r = report_ref(s)?;
        let pg = r
            .pages
            .get(page_index(r, str_param(p, "page")?)?)
            .ok_or("internal: page index out of range")?;
        let v = pg
            .visuals
            .get(visual_index(pg, visual)?)
            .ok_or("internal: visual index out of range")?;
        let theme = crate::theme::resolve(r);
        let mut own = of_visual(v, theme.as_ref())
            .ok_or_else(|| format!("`{}` has no setting of an identity to save", v.name))?;
        // (the icons name the visual's values: they are its data, not a style to share)
        if let Some(o) = own.as_object_mut() {
            o.shift_remove("icons");
        }
        // what a kind has no use for comes from the report's identity
        if let Some(current) = kept(r).get("current").and_then(Value::as_str)
            && let Ok(base) = find(r, current)
        {
            own = over(base.settings, &own);
        }
        // its title is its own
        if let Some(t) = own.get_mut("title").and_then(Value::as_object_mut) {
            t.shift_remove("text");
        }
        own
    } else {
        let r = report_ref(s)?;
        let current = kept(r).get("current").and_then(Value::as_str).map(str::to_string);
        find(
            r,
            &current.ok_or("the report has no identity to save: give `settings`, or a `visual`")?,
        )?
        .settings
    };
    store(s, Named { name, settings }, Vec::new())
}

/// `own` over `base`, setting by setting.
fn over(mut base: Value, own: &Value) -> Value {
    for (section, keys) in own.as_object().into_iter().flatten() {
        for (k, x) in keys.as_object().into_iter().flatten() {
            if !base[section].is_object() {
                base[section] = json!({});
            }
            base[section][k] = x.clone();
        }
    }
    base
}

/// Keeps `i` in the report.
fn store(s: &mut Session, i: Named, ignored: Vec<String>) -> Result<Value, String> {
    let (_, r) = parts(s)?;
    let mut k = kept(r);
    let mut all = saved(&k);
    let replaced = all.iter().any(|x| same_name(&x.name, &i.name));
    all.retain(|x| !same_name(&x.name, &i.name));
    if all.len() >= MAX_SAVED {
        return Err(format!(
            "the report keeps {MAX_SAVED} identities already: delete one first"
        ));
    }
    all.push(i.clone());
    let list: Map<String, Value> = all.into_iter().map(|x| (x.name, x.settings)).collect();
    k.insert("saved".into(), Value::Object(list));
    keep(r, &k);
    s.report_dirty = true;
    Ok(json!({"identity": i.name, "settings": i.settings, "replaced": replaced, "ignored": ignored}))
}

/// `identity.delete {name}`.
pub(crate) fn identity_delete(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name"])?;
    let name = str_param(p, "name")?;
    let (_, r) = parts(s)?;
    let mut k = kept(r);
    let mut all = saved(&k);
    let n = all.len();
    all.retain(|x| !same_name(&x.name, name));
    if all.len() == n {
        return Err(if ready().iter().any(|i| same_name(&i.name, name)) {
            format!("`{}` is a ready identity: it stays", clip(name))
        } else {
            format!("the report keeps no identity `{}`", clip(name))
        });
    }
    if all.is_empty() {
        k.shift_remove("saved");
    } else {
        let list: Map<String, Value> = all.into_iter().map(|x| (x.name, x.settings)).collect();
        k.insert("saved".into(), Value::Object(list));
    }
    keep(r, &k);
    s.report_dirty = true;
    Ok(json!({"deleted": name.trim()}))
}

/// `identity.export {name, path, overwrite?}`.
pub(crate) fn identity_export(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["name", "path", "overwrite"])?;
    let i = find(report_ref(s)?, str_param(p, "name")?)?;
    let path = Path::new(str_param(p, "path")?);
    if path.exists() && !opt_bool(p, "overwrite")?.unwrap_or(false) {
        return Err(format!(
            "{} exists (pass overwrite: true to replace it)",
            path.display()
        ));
    }
    let text = file_text(&i, crate::patterns::for_file(report_ref(s)?, &i.settings))?;
    bicraft_env::files::replace(path, text.as_bytes()).map_err(|e| {
        format!(
            "cannot write {}: {}",
            path.display(),
            bicraft_env::files::explain(&e)
        )
    })?;
    Ok(json!({"identity": i.name, "path": path.display().to_string(), "bytes": text.len()}))
}

/// `identity.import {path, name?}`.
pub(crate) fn identity_import(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["path", "name"])?;
    let path = Path::new(str_param(p, "path")?);
    let cannot = |e: std::io::Error| format!("cannot read {}: {e}", path.display());
    let len = std::fs::metadata(path).map_err(cannot)?.len();
    let too_long = |most: u64| {
        Err(format!(
            "{} is {len} bytes; an identity's file has {most} at most",
            path.display()
        ))
    };
    if len > MAX_FILE_IMAGES {
        return too_long(MAX_FILE_IMAGES);
    }
    let bytes = std::fs::read(path).map_err(cannot)?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{} is not a text", path.display()))?;
    let images = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}'))
        .ok()
        .and_then(|mut v| v.get_mut("images").map(Value::take));
    if len > MAX_FILE && images.is_none() {
        return too_long(MAX_FILE);
    }
    let (mut i, ignored) = parse_file(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if let Some(n) = opt_str(p, "name")? {
        i.name = name_of(n)?;
    } else if ready().iter().any(|r| same_name(&r.name, &i.name)) {
        // a ready one brought back, changed or not, stands beside it
        i.name = name_of(&format!("{} 2", i.name))?;
    }
    if ready().iter().any(|r| same_name(&r.name, &i.name)) {
        return Err(format!(
            "`{}` is the name of a ready identity: choose another",
            i.name
        ));
    }
    crate::patterns::from_file(s, images.as_ref(), &mut i.settings)?;
    store(s, i, ignored)
}
