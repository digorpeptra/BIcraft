//! `report.repair` and the matching `report.validate` errors: report defects Power BI Desktop
//! cannot open that bicraft can rewrite safely.
//!
//! - **Suffixed duplicate queryRefs.** Before it reused the first queryRef, bicraft gave a second
//!   projection of the same field (a scatter chart's Y and Size) a suffixed queryRef
//!   (`Sum(Sales.Qty)1`), so the query selected the field twice and Desktop 2.158 failed the
//!   visual. An unchanged query is written back as is, so files saved then keep the defect. The
//!   repair points every projection of the field at its first queryRef, which also drops the
//!   duplicate select item of a legacy `prototypeQuery` on save. Projections of different fields
//!   are never touched, whatever their names.
//! - **Shifted group members.** Up to 0.9.0 bicraft saved a group member's position on the page;
//!   the format's is relative to the group (docs/formats/pbir.md, "Visual groups"), so Desktop, and
//!   bicraft since, draw it off by the group's own position (gap G645). A group is the box of its
//!   members: one whose members leave it as the format reads them, and all fit in it as positions on
//!   the page, was saved so. The repair puts them back; a group without a doubt is not touched.
//! - **Two names of one folder** (`report_twins.rs`).

use std::collections::HashMap;

use bicraft_report::{Page, Position, Report, Visual, query};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_str};
use crate::report::{page_index, parts, visual_index};

fn message(visual: &str, kept: &str, duplicate: &str) -> String {
    format!(
        "visual `{visual}` projects the same field under two queryRefs, `{kept}` and \
         `{duplicate}`: its query selects the field twice and Power BI Desktop fails it; \
         run report.repair (or re-bind the visual's fields) to use `{kept}` for both"
    )
}

/// `report.validate` errors: visuals whose query projects one field under two queryRefs.
pub(crate) fn validation_issues(r: &Report) -> Vec<(bool, Value, String)> {
    let mut out = crate::report_twins::validation_issues(r);
    for page in &r.pages {
        for v in &page.visuals {
            // The query a writer emits: re-bound fields regenerate (and so repair) it.
            for (kept, duplicate) in query::duplicate_refs(query::effective(v).as_ref()) {
                out.push((
                    true,
                    json!({"page": page.display_name, "visual": v.name, "part": "query",
                           "query_ref": duplicate}),
                    message(&v.name, &kept, &duplicate),
                ));
            }
        }
    }
    for page in &r.pages {
        for g in shifted_groups(page) {
            out.push((
                false,
                json!({"page": page.display_name, "visual": g.name}),
                format!(
                    "the {} visuals of this group are drawn outside it, as Power BI Desktop draws them: \
                     BIcraft 0.9.0 and before saved their positions wrongly; run report.repair to put them \
                     back in the group",
                    g.members.len()
                ),
            ));
        }
    }
    out
}

/// The groups of `r` whose visuals are drawn outside them (G645), each with its page: what an opening says.
pub(crate) fn drawn_outside(r: &Report) -> Vec<String> {
    let of = |page: &Page| {
        let groups = shifted_groups(page).into_iter();
        let named = groups.map(|g| format!("{} ({})", group_title(page, &g), page.display_name));
        named.collect::<Vec<_>>()
    };
    r.pages.iter().flat_map(of).collect()
}

/// The name a user knows the group by.
fn group_title(page: &Page, g: &Shifted) -> String {
    let group = page.visuals.get(g.group).and_then(|v| v.extra.get("visualGroup"));
    let title = group.and_then(|x| x.get("displayName")).and_then(Value::as_str);
    title.unwrap_or(&g.name).to_string()
}

/// How far a member may stick out of its group: positions are rounded when written.
const EDGE: f64 = 1.0;
/// Deepest nesting of groups followed.
const MAX_GROUPS: usize = 32;

/// The members of the group at `group`, nested groups' included, each with its parent's index.
/// `children`: the page's visuals by the lower-case name of their group.
fn members_of(page: &Page, children: &HashMap<String, Vec<usize>>, group: usize) -> HashMap<usize, usize> {
    let mut out = HashMap::new();
    let mut level = vec![group];
    for _ in 0..MAX_GROUPS {
        let mut next = Vec::new();
        for g in level {
            let name = page.visuals.get(g).map(|v| v.name.to_lowercase());
            for i in name.and_then(|n| children.get(&n)).into_iter().flatten() {
                if *i != group && !out.contains_key(i) {
                    out.insert(*i, g);
                    next.push(*i);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    out
}

/// An outermost group whose members were saved with their positions on the page.
struct Shifted {
    /// The group's index on its page.
    group: usize,
    name: String,
    /// Each member's index and the position it had on the page.
    members: Vec<(usize, f64, f64)>,
}

/// How many groups of the report were saved shifted.
pub(crate) fn shifted_count(r: &Report) -> usize {
    r.pages.iter().map(|p| shifted_groups(p).len()).sum()
}

/// The groups of `page` saved shifted.
fn shifted_groups(page: &Page) -> Vec<Shifted> {
    let within = |x: f64, y: f64, v: &Position, gx: f64, gy: f64, g: &Position| {
        x >= gx - EDGE
            && y >= gy - EDGE
            && x + v.width <= gx + g.width + EDGE
            && y + v.height <= gy + g.height + EDGE
    };
    let mut children: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, v) in page.visuals.iter().enumerate() {
        if let Some(parent) = &v.parent_group {
            children.entry(parent.to_lowercase()).or_default().push(i);
        }
    }
    let mut out = Vec::new();
    for (g, group) in page.visuals.iter().enumerate() {
        if group.visual_type.is_some() || group.parent_group.is_some() {
            continue;
        }
        let members = members_of(page, &children, g);
        let at = |i: usize| page.visuals.get(i).map(|v| &v.position);
        // the position in the file: on the page less the parent's
        let saved = |i: usize| match members.get(&i) {
            Some(parent) => {
                let (v, p) = (at(i)?, at(*parent)?);
                Some((v.x - p.x, v.y - p.y))
            }
            None => at(i).map(|v| (v.x, v.y)),
        };
        let mut back = Vec::new();
        let mut outside = false;
        let mut fits = true;
        for (i, parent) in &members {
            let (Some(v), Some(p), Some(xy), Some(pxy)) = (at(*i), at(*parent), saved(*i), saved(*parent))
            else {
                continue;
            };
            outside |= !within(v.x, v.y, v, p.x, p.y, p);
            fits &= within(xy.0, xy.1, v, pxy.0, pxy.1, p);
            back.push((*i, xy.0, xy.1));
        }
        if outside && fits {
            out.push(Shifted {
                group: g,
                name: group.name.clone(),
                members: back,
            });
        }
    }
    out
}

/// Points `metadata` selectors of `v`'s formatting objects at `kept` instead of `duplicate`,
/// unless the object already has an entry with the resulting selector.
fn rename_selectors(v: &mut Visual, kept: &str, duplicate: &str) {
    let Some(objects) = v.visual_extra.get_mut("objects").and_then(Value::as_object_mut) else {
        return;
    };
    for entries in objects.values_mut() {
        let Some(entries) = entries.as_array_mut() else {
            continue;
        };
        let selectors: Vec<Value> = entries
            .iter()
            .filter_map(|e| e.get("selector").cloned())
            .collect();
        for e in entries.iter_mut() {
            let Some(selector) = e.get_mut("selector") else {
                continue;
            };
            if selector.get("metadata").and_then(Value::as_str) != Some(duplicate) {
                continue;
            }
            let mut renamed = selector.clone();
            if let Some(o) = renamed.as_object_mut() {
                o.insert("metadata".into(), json!(kept));
            }
            if !selectors.contains(&renamed) {
                *selector = renamed;
            }
        }
    }
}

/// Repairs one visual; returns the `(kept, duplicate)` pairs it fixed.
/// When the bindings were edited since the query was read, the query is replaced by the one the
/// writers would emit (already deduplicated), so formatting selectors are repaired too.
fn repair_visual(v: &mut Visual) -> Vec<(String, String)> {
    let raw = v.visual_extra.get("query");
    let pairs = query::duplicate_refs(raw);
    if pairs.is_empty() {
        return pairs;
    }
    if query::derive(raw) == v.fields {
        if let Some(q) = v.visual_extra.get_mut("query") {
            query::dedupe_refs(q);
        }
    } else {
        match query::effective(v) {
            Some(q) => {
                v.visual_extra.insert("query".into(), q);
            }
            None => {
                v.visual_extra.shift_remove("query");
            }
        }
    }
    for (kept, duplicate) in &pairs {
        rename_selectors(v, kept, duplicate);
    }
    pairs
}

/// `report.repair {page?, visual?}`.
pub(crate) fn report_repair(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual"])?;
    let page_key = opt_str(p, "page")?;
    let visual_key = opt_str(p, "visual")?;
    if visual_key.is_some() && page_key.is_none() {
        return Err("`visual` needs `page`".into());
    }
    let (_, r) = parts(s)?;
    let pages: Vec<usize> = match page_key {
        Some(k) => vec![page_index(r, k)?],
        None => (0..r.pages.len()).collect(),
    };
    // (whatever page was asked for, the report is not saved with two names of one folder)
    let mut fixed = crate::report_twins::repair(r);
    for pi in pages {
        let Some(page) = r.pages.get_mut(pi) else {
            continue;
        };
        let visuals: Vec<usize> = match visual_key {
            Some(k) => vec![visual_index(page, k)?],
            None => (0..page.visuals.len()).collect(),
        };
        let display = page.display_name.clone();
        for g in shifted_groups(page) {
            let members = g.members;
            // one visual asked for: its whole group, or nothing
            if visual_key.is_some()
                && !visuals
                    .iter()
                    .any(|i| *i == g.group || members.iter().any(|m| m.0 == *i))
            {
                continue;
            }
            let moved = members.len();
            for (i, x, y) in members {
                if let Some(v) = page.visuals.get_mut(i) {
                    v.position.x = x;
                    v.position.y = y;
                }
            }
            fixed.push(json!({"page": display, "visual": g.name, "kind": "shifted_group", "moved": moved}));
        }
        for vi in visuals {
            let Some(v) = page.visuals.get_mut(vi) else {
                continue;
            };
            for (kept, duplicate) in repair_visual(v) {
                fixed.push(
                    json!({"page": display, "visual": v.name, "kind": "duplicate_query_ref",
                                  "kept": kept, "replaced": duplicate}),
                );
            }
        }
    }
    if !fixed.is_empty() {
        s.report_dirty = true;
    }
    Ok(json!({"count": fixed.len(), "fixed": fixed}))
}
