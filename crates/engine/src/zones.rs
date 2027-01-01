//! The zones of BIcraft's visuals across a page (docs/formats/visual-zones.md): `zones.same` gives
//! visuals the zones another has, `zones.align` one chart zone, so that their axes line up. One
//! visual's zones are ordinary settings of its format pane (`visual.format`, `crate::identity`).
//!
//! Role: edit report visual

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_render::identity::{KEYS, ZONES, applies, object_of};
use bicraft_render::zones::Zones;
use bicraft_report::Visual;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::identity::{kind_of, of_visual, write_lit};
use crate::params::{allow, str_param};
use crate::report::{page_at_mut, page_index, parts, report_ref, visual_index};

/// Most visuals one command places.
const MAX_VISUALS: usize = 200;
/// The least a chart keeps of its visual, in percent.
const LEAST: f64 = 10.0;

/// The page a command names, and its visuals (`visual` and `visuals`), each once.
fn named(s: &Session, p: &Value) -> Result<(usize, Vec<usize>), String> {
    let r = report_ref(s)?;
    let pi = page_index(r, str_param(p, "page")?)?;
    let page = r.pages.get(pi).ok_or("internal: page index out of range")?;
    let mut keys = vec![str_param(p, "visual")?];
    if let Some(l) = p.get("visuals").filter(|v| !v.is_null()) {
        for v in l.as_array().ok_or("`visuals` must be a list of visual names")? {
            keys.push(v.as_str().ok_or("`visuals` must be a list of visual names")?);
        }
    }
    if keys.len() > MAX_VISUALS {
        return Err(format!("more than {MAX_VISUALS} visuals at once"));
    }
    let mut out = Vec::new();
    for k in keys {
        let i = visual_index(page, k)?;
        if !out.contains(&i) {
            out.push(i);
        }
    }
    Ok((pi, out))
}

/// The kind of `v`, which must be one of our visuals.
fn ours(v: &Visual) -> Result<&'static str, String> {
    v.visual_type.as_deref().and_then(kind_of).ok_or_else(|| {
        format!(
            "`{}` is not one of BIcraft's visuals: the public format places its legend (legend.position), \
             not its zones",
            v.name
        )
    })
}

/// Brings the packages of the visuals at `at` to the version that places their zones; their names.
fn ready(s: &mut Session, pi: usize, at: &[usize]) -> Result<Vec<(String, &'static str)>, String> {
    let mut names = Vec::new();
    let mut packages = Vec::new();
    let page = report_ref(s)?
        .pages
        .get(pi)
        .ok_or("internal: page index out of range")?;
    for i in at {
        let v = page
            .visuals
            .get(*i)
            .ok_or("internal: visual index out of range")?;
        names.push((v.name.clone(), ours(v)?));
        packages.extend(v.visual_type.as_deref().and_then(crate::builtin_visuals::find));
    }
    for b in packages {
        crate::builtin_visuals::ensure(s, b)?;
    }
    Ok(names)
}

/// Clears the zones `sections` visual `v` sets itself and writes `zones`, those with a meaning in it.
fn write(v: &mut Visual, kind: &str, sections: &[&str], zones: &Map<String, Value>) -> Result<(), String> {
    if let Some(o) = v.visual_extra.get_mut("objects").and_then(Value::as_object_mut) {
        o.retain(|name, _| !sections.iter().any(|s| object_of(s) == *name));
        if o.is_empty() {
            v.visual_extra.shift_remove("objects");
        }
    }
    for k in KEYS
        .iter()
        .filter(|k| sections.contains(&k.section) && applies(kind, k))
    {
        if let Some(x) = zones.get(k.section).and_then(|s| s.get(k.key)) {
            write_lit(v, k, x)?;
        }
    }
    Ok(())
}

/// Writes `zones` of each visual at `at`.
fn put(
    s: &mut Session,
    pi: usize,
    at: &[usize],
    sections: &[&str],
    zones: &dyn Fn(usize) -> Map<String, Value>,
) -> Result<(), String> {
    let (_, r) = parts(s)?;
    let page = page_at_mut(r, pi)?;
    for (n, i) in at.iter().enumerate() {
        let v = page
            .visuals
            .get_mut(*i)
            .ok_or("internal: visual index out of range")?;
        let kind = ours(v)?;
        write(v, kind, sections, &zones(n))?;
    }
    s.report_dirty = true;
    Ok(())
}

/// `zones.same {page, visual, visuals?, as}`.
pub(crate) fn same(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual", "visuals", "as"])?;
    let (pi, mut at) = named(s, p)?;
    let from = str_param(p, "as")?;
    let r = report_ref(s)?;
    let page = r.pages.get(pi).ok_or("internal: page index out of range")?;
    let model = visual_index(page, from)?;
    let v = page
        .visuals
        .get(model)
        .ok_or("internal: visual index out of range")?;
    ours(v)?;
    let theme = crate::theme::resolve(r);
    let mut zones = of_visual(v, theme.as_ref())
        .and_then(|z| z.as_object().cloned())
        .unwrap_or_default();
    zones.retain(|section, _| ZONES.contains(&section.as_str()));
    let as_name = v.name.clone();
    at.retain(|i| *i != model);
    if at.is_empty() {
        return Err("`as` is the visual itself: name another one".into());
    }
    let names = ready(s, pi, &at)?;
    put(s, pi, &at, &ZONES, &|_| zones.clone())?;
    let names: Vec<String> = names.into_iter().map(|(n, _)| n).collect();
    Ok(json!({"visuals": names, "as": as_name, "zones": zones}))
}

/// Where the zones of the visuals `names` of page `pi` stand as they are drawn now.
fn drawn(s: &Session, pi: usize, names: &[String]) -> Result<Vec<Zones>, String> {
    let limits = crate::snapshot::SnapshotLimits {
        validate: false,
        ..Default::default()
    };
    let mut snap = s.snapshot_of_pages(&s.interactions, &limits, &[pi]);
    if let Some(l) = snap
        .pointer_mut(&format!("/report/pages/{pi}/visuals"))
        .and_then(Value::as_array_mut)
    {
        l.retain(|v| {
            v.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| names.iter().any(|x| x == n))
        });
    }
    let opts = bicraft_render::RenderOptions {
        badges: false,
        zones_of: names.to_vec(),
        ..Default::default()
    };
    let assets: HashMap<String, Arc<[u8]>> = HashMap::new();
    crate::view_drawings::with_fonts(|fonts| {
        bicraft_render::render_page(&snap, pi, &assets, fonts, &opts)
            .map(|img| img.zones)
            .map_err(|e| e.to_string())
    })
}

/// The span a side of the charts shares: the one of every chart where the visuals face each other along
/// it (`far`: the wanted end), else the deepest margin, the same in each visual.
struct Span {
    /// Each visual's own start and length on the page.
    of: Vec<(f64, f64)>,
    /// Each chart's start and end on the page.
    at: Vec<(f64, f64)>,
}

impl Span {
    /// The start and the length of each chart in percent of its visual.
    fn shared(&self) -> Vec<(f64, f64)> {
        let max = |l: &mut dyn Iterator<Item = f64>| l.fold(f64::NEG_INFINITY, f64::max);
        let min = |l: &mut dyn Iterator<Item = f64>| l.fold(f64::INFINITY, f64::min);
        let (a, b) = (
            max(&mut self.at.iter().map(|x| x.0)),
            min(&mut self.at.iter().map(|x| x.1)),
        );
        let least = min(&mut self.of.iter().map(|x| x.1));
        // the visuals stand under one another (or side by side): one edge on the page
        let facing = b - a >= least * 0.3;
        let before = max(&mut self.at.iter().zip(&self.of).map(|(c, v)| c.0 - v.0));
        let after = max(&mut self.at.iter().zip(&self.of).map(|(c, v)| v.0 + v.1 - c.1));
        self.of
            .iter()
            .map(|(from, long)| {
                let (x0, x1) = if facing {
                    (a - from, b - from)
                } else {
                    (before, long - after)
                };
                let pc = |n: f64| (n / long.max(1.0) * 100_000.0).round() / 1000.0;
                let start = pc(x0).clamp(0.0, 100.0 - LEAST);
                (start, pc(x1 - x0).clamp(LEAST, 100.0 - start))
            })
            .collect()
    }
}

/// `zones.align {page, visual, visuals}`.
pub(crate) fn align(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual", "visuals"])?;
    let (pi, at) = named(s, p)?;
    if at.len() < 2 {
        return Err("name two visuals or more: `visual` and `visuals`".into());
    }
    let names = ready(s, pi, &at)?;
    let list: Vec<String> = names.iter().map(|(n, _)| n.clone()).collect();
    let found = drawn(s, pi, &list)?;
    let mut charts = Vec::new();
    for n in &list {
        let z = found.iter().find(|z| z.visual == *n);
        let Some((z, c)) = z.and_then(|z| Some((z, z.chart?))) else {
            return Err(format!(
                "`{n}` draws no chart: it has no data, or no room for one"
            ));
        };
        charts.push((z.whole, c));
    }
    let span = |i: usize, j: usize| Span {
        of: charts
            .iter()
            .filter_map(|(v, _)| Some((*v.get(i)?, *v.get(j)?)))
            .collect(),
        at: charts
            .iter()
            .filter_map(|(_, c)| Some((*c.get(i)?, c.get(i)? + c.get(j)?)))
            .collect(),
    };
    let boxes: Vec<Value> = span(0, 2)
        .shared()
        .into_iter()
        .zip(span(1, 3).shared())
        .map(|((x, w), (y, h))| json!({"x": x, "y": y, "width": w, "height": h}))
        .collect();
    put(s, pi, &at, &["chartZone"], &|n| {
        let mut m = Map::new();
        m.insert("chartZone".into(), boxes.get(n).cloned().unwrap_or_default());
        m
    })?;
    let out: Vec<Value> = list
        .iter()
        .zip(&boxes)
        .map(|(n, b)| json!({"visual": n, "chart": b}))
        .collect();
    Ok(json!({"visuals": out}))
}
