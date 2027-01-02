//! The versions of BIcraft's visuals a report holds: what an earlier one does not read, and the command that
//! brings them to this build's.
//!
//! Power BI draws a visual with the package the report carries, and gives it only the settings that package's
//! capabilities declare. So a setting of a newer version has no effect there until the package is replaced
//! (docs/dev/community-visuals.md "Versions"). What an earlier package reads is asked of the package itself:
//! no list of versions to keep beside the settings.
//! Role: edit visual

use bicraft_report::{Report, Visual};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::builtin_visuals::{self as own, BuiltinVisual};
use crate::params::{allow, str_param};
use crate::visual_props::{Lit, decode_literal};

/// Most settings without effect named for one visual.
const MAX_NAMED: usize = 40;
/// Most names `visuals` takes.
const MAX_NAMES: usize = 64;

/// A package of an earlier version, as a report holds it.
#[derive(Debug)]
pub(crate) struct Earlier {
    pub version: String,
    /// The formatting objects its capabilities declare; none when they do not read, and nothing is then said of
    /// a setting.
    objects: Option<Value>,
}

impl Earlier {
    pub(crate) fn new(version: String, objects: Option<Value>) -> Self {
        let objects = objects.filter(|o| o.as_object().is_some_and(|o| !o.is_empty()));
        Self { version, objects }
    }

    /// Whether this package reads `value` of `object.property`, a setting of the visual `b`: always when this build's
    /// does not declare it either (it is then no setting of a newer version).
    fn reads(&self, b: &BuiltinVisual, object: &str, property: &str, value: &Value) -> bool {
        let of = |objects: &Value| objects.get(object)?.get("properties")?.get(property).cloned();
        let (Some(held), Some(now)) = (&self.objects, b.objects().and_then(of)) else {
            return true;
        };
        let Some(held) = of(held) else {
            return false;
        };
        // a choice of a list that the earlier list does not have
        let Some(Lit::Text(chosen)) = decode_literal(value) else {
            return true;
        };
        let has = |p: &Value| {
            let list = p.pointer("/type/enumeration").and_then(Value::as_array)?;
            Some(
                list.iter()
                    .any(|i| i.get("value").and_then(Value::as_str) == Some(chosen.as_str())),
            )
        };
        !(has(&now) == Some(true) && has(&held) == Some(false))
    }

    /// The settings of `v` this package does not read (`object.property`, each once), in their order.
    pub(crate) fn without_effect(&self, b: &BuiltinVisual, v: &Visual) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (object, property, value) in settings(v) {
            let name = format!("{object}.{property}");
            if out.len() < MAX_NAMED && !out.contains(&name) && !self.reads(b, object, property, value) {
                out.push(name);
            }
        }
        out
    }

    /// `v` as this package reads it, without the settings it does not; none when it reads them all.
    pub(crate) fn as_read(&self, b: &BuiltinVisual, v: &Visual) -> Option<Visual> {
        settings(v).find(|(o, p, x)| !self.reads(b, o, p, x))?;
        let mut v = v.clone();
        for (object, entries) in v.visual_extra.get_mut("objects").and_then(Value::as_object_mut)? {
            for e in entries.as_array_mut().into_iter().flatten() {
                if let Some(props) = e.get_mut("properties").and_then(Value::as_object_mut) {
                    props.retain(|p, x| self.reads(b, object, p, x));
                }
            }
        }
        Some(v)
    }
}

/// The settings of `v`'s own objects: object, property and value.
fn settings(v: &Visual) -> impl Iterator<Item = (&str, &str, &Value)> {
    v.visual_extra
        .get("objects")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .flat_map(|(object, entries)| {
            entries
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| e.get("properties").and_then(Value::as_object))
                .flatten()
                .map(move |(p, x)| (object.as_str(), p.as_str(), x))
        })
}

/// `out`, the answer to a formatting command of parameters `p`, with a warning when the package the report holds of
/// a BIcraft visual does not read what was set.
pub(crate) fn with_warning(s: &Session, p: &Value, mut out: Value) -> Value {
    if let Some(w) = warning(s, p)
        && let Some(warnings) = out.get_mut("warnings").and_then(Value::as_array_mut)
    {
        warnings.push(json!(w));
    }
    out
}

/// What [`with_warning`] says.
fn warning(s: &Session, p: &Value) -> Option<String> {
    let r = crate::report::report_ref(s).ok()?;
    let page = r
        .pages
        .get(crate::report::page_index(r, str_param(p, "page").ok()?).ok()?)?;
    let v = page
        .visuals
        .get(crate::report::visual_index(page, str_param(p, "visual").ok()?).ok()?)?;
    let b = own::find(v.visual_type.as_deref()?)?;
    let mut set: Vec<String> = p
        .get("objects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|i| i.get("value").is_some_and(|x| !x.is_null()))
        .filter_map(|i| {
            let of = |k: &str| i.get(k).and_then(Value::as_str);
            Some(format!("{}.{}", of("object")?, of("property")?))
        })
        .collect();
    // (a color for a value goes to the colors by name)
    if ["colors", "series", "color"].iter().any(|k| p.get(*k).is_some()) {
        set.push("idFills.named".into());
    }
    let held = own::earlier(r, b)?;
    let none: Vec<String> = held
        .without_effect(b, v)
        .into_iter()
        .filter(|n| set.contains(n))
        .collect();
    (!none.is_empty()).then(|| {
        format!(
            "{} {} no effect: the report holds version {} of {}, and {} came later. \
             report.update_visuals brings it to version {}; its look may change",
            none.join(", "),
            if none.len() == 1 { "has" } else { "have" },
            held.version,
            b.display_name,
            if none.len() == 1 {
                "this setting"
            } else {
                "these settings"
            },
            b.version,
        )
    })
}

/// The snapshot's `earlier_version` of a visual whose package is an earlier one: `{version, current, without_effect}`.
pub(crate) fn snapshot(held: &Earlier, b: &BuiltinVisual, v: &Visual) -> Value {
    json!({
        "version": held.version,
        "current": b.version,
        "without_effect": held.without_effect(b, v),
    })
}

/// The visuals `p` names (`visuals`: names or guids), else all of BIcraft's.
fn wanted(p: &Value) -> Result<Vec<&'static BuiltinVisual>, String> {
    let list = match p.get("visuals") {
        None | Some(Value::Null) => return Ok(own::VISUALS.iter().collect()),
        Some(Value::Array(l)) if l.len() <= MAX_NAMES => l,
        Some(Value::Array(l)) => {
            return Err(format!("`visuals` lists {} names; at most {MAX_NAMES}", l.len()));
        }
        Some(_) => return Err("`visuals` must be a list of names of BIcraft's visuals".into()),
    };
    let mut out: Vec<&'static BuiltinVisual> = Vec::new();
    for x in list {
        let name = x.as_str().ok_or("`visuals` must be a list of names")?;
        let b = own::find(name.trim()).ok_or_else(|| {
            format!(
                "`{}` is not one of BIcraft's visuals (report.custom_visuals `bicraft` lists them)",
                name.chars().take(80).collect::<String>()
            )
        })?;
        if !out.iter().any(|o| o.guid == b.guid) {
            out.push(b);
        }
    }
    Ok(out)
}

/// `report.update_visuals {visuals?, dry_run?}`: the packages of BIcraft's visuals the report uses, brought to this
/// build's version.
pub(crate) fn report_update_visuals(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["visuals", "dry_run"])?;
    let dry = match p.get("dry_run") {
        None | Some(Value::Null) => false,
        Some(x) => x.as_bool().ok_or("`dry_run` must be true or false")?,
    };
    let wanted = wanted(p)?;
    crate::custom_visuals::takes_packages(s)?;
    let r = crate::report::report_ref(s)?;
    let (mut old, mut current, mut newer) = (Vec::new(), Vec::new(), Vec::new());
    for b in wanted {
        let used = crate::custom_visuals::used_by(r, b.guid);
        if used.is_empty() {
            continue;
        }
        let mut row = Map::new();
        row.insert("name".into(), json!(b.name));
        row.insert("display_name".into(), json!(b.display_name));
        match own::held(r, b)? {
            own::Held::Current => {
                row.insert("version".into(), json!(b.version));
                current.push(Value::Object(row));
            }
            own::Held::Newer(v) => {
                row.insert("version".into(), json!(v));
                newer.push(Value::Object(row));
            }
            own::Held::Older(v) => {
                let gained: Vec<Value> = own::earlier(r, b)
                    .into_iter()
                    .flat_map(|held| {
                        visuals_of(r, b)
                            .map(|v| (v.name.clone(), held.without_effect(b, v)))
                            .filter(|(_, l)| !l.is_empty())
                            .map(|(name, l)| json!({"visual": name, "settings": l}))
                            .collect::<Vec<_>>()
                    })
                    .collect();
                row.insert("from".into(), json!(v));
                row.insert("to".into(), json!(b.version));
                row.insert("used_by".into(), Value::Array(used));
                if !gained.is_empty() {
                    row.insert("take_effect".into(), Value::Array(gained));
                }
                old.push((b, Value::Object(row)));
            }
        }
    }
    let mut said = Vec::new();
    if !dry {
        own::make_ready(old.iter().map(|(b, _)| b.guid));
        // every package is built before the first is replaced
        for (b, _) in &old {
            (b.package)(b.guid)?;
        }
        for (b, _) in &old {
            own::ensure(s, b)?;
        }
        // a setting an earlier BIcraft gave to one value, where Power BI wants the whole row
        crate::row_selectors::complete_all(s);
        // an identity or a spec an earlier BIcraft did not say over the base theme's settings (G1490)
        said = crate::identity::say_all(s)?;
        said.extend(crate::spec_visual::say_all(s)?);
        said.sort();
        said.dedup();
    }
    Ok(json!({
        "updated": old.into_iter().map(|(_, row)| row).collect::<Vec<_>>(),
        "current": current,
        "newer": newer,
        "said_over_theme": said,
        "dry_run": dry,
    }))
}

/// The report's visuals of the kind `b`.
fn visuals_of<'a>(r: &'a Report, b: &'a BuiltinVisual) -> impl Iterator<Item = &'a Visual> {
    r.pages.iter().flat_map(|p| &p.visuals).filter(move |v| {
        v.visual_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case(b.guid))
    })
}
