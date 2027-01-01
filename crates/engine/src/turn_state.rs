//! What a report keeps of a visual outside of it, turned for Power BI Desktop with the visual
//! (`crate::turn`): its place and its formatting on a phone (`mobile.json`), and its sort and its
//! formatting in each bookmark. Turning twice gives back what there was, so one function does both
//! ways and Desktop's own additions are read back like ours.
//!
//! Role: convert report layout (desktop-compatible)

use std::sync::Arc;

use bicraft_render::phone::WIDTH as PHONE_WIDTH;
use bicraft_report::{NamedDocument, Resource, Visual};
use serde_json::{Value, json};

use crate::turn::{across, expr};
use crate::turn_rules::{self as rules, GROUPS, Kind, literal, mirror};

/// Entries of one object that are turned.
const MAX_ENTRIES: usize = 2000;

/// Turns the settings `state` holds of visual `v`, under `merge` in a bookmark. `'Auto'` stays: its other side
/// would be read back as a side the author chose.
fn formatting(state: &mut Value, v: &Visual, merge: bool) -> bool {
    let mut any = false;
    for r in rules::of_type(v).filter(|r| !matches!(r.kind, Kind::Own | Kind::Grow)) {
        let group = GROUPS.get(r.group).and_then(|g| state.get_mut(*g));
        let group = if merge {
            group.and_then(|g| g.get_mut("merge"))
        } else {
            group
        };
        let list = group
            .and_then(|g| g.get_mut(r.object))
            .and_then(Value::as_array_mut);
        for e in list.into_iter().flatten().take(MAX_ENTRIES) {
            if let Some(p) = e.get_mut("properties").and_then(|p| p.get_mut(r.property))
                && let Some(new) = literal(p)
                    .filter(|x| *x != "'Auto'")
                    .and_then(|x| mirror(r.kind, x))
            {
                *p = expr(new);
                any = true;
            }
        }
    }
    any
}

/// Sorts each field of a bookmark's `orderBy` the other way, when every direction is known.
fn order(single: &mut Value) -> bool {
    let Some(list) = single.get_mut("orderBy").and_then(Value::as_array_mut) else {
        return false;
    };
    let other = |s: &Value| match s.get("Direction")?.as_u64()? {
        1 => Some(2),
        2 => Some(1),
        _ => None,
    };
    let Some(turned) = list.iter().map(other).collect::<Option<Vec<u64>>>() else {
        return false;
    };
    for (s, d) in list.iter_mut().zip(turned) {
        if let Some(s) = s.as_object_mut() {
            s.insert("Direction".into(), json!(d));
        }
    }
    true
}

/// Turns what each bookmark keeps of visual `v` of page `page`; its sort when `sorted`.
pub(crate) fn bookmarks(list: &mut [NamedDocument], page: &str, v: &Visual, sorted: bool) {
    for b in list {
        let mut state = match single(&b.document, page, &v.name) {
            Some(s) => s.clone(),
            None => continue,
        };
        let sort = sorted && order(&mut state);
        if (formatting(&mut state, v, true) || sort)
            && let Some(place) = single_mut(Arc::make_mut(&mut b.document), page, &v.name)
        {
            *place = state;
        }
    }
}

fn single<'a>(document: &'a Value, page: &str, visual: &str) -> Option<&'a Value> {
    let section = document.get("explorationState")?.get("sections")?.get(page)?;
    section.get("visualContainers")?.get(visual)?.get("singleVisual")
}

fn single_mut<'a>(document: &'a mut Value, page: &str, visual: &str) -> Option<&'a mut Value> {
    let state = document.get_mut("explorationState")?;
    let section = state.get_mut("sections")?.get_mut(page)?;
    let container = section.get_mut("visualContainers")?.get_mut(visual)?;
    container.get_mut("singleVisual")
}

/// Turns the phone layout of visual `v` of page `page`: its formatting when `turned`, its place when the
/// page's places are (`mirrored`).
pub(crate) fn phone(files: &mut [Resource], page: &str, v: &Visual, turned: bool, mirrored: bool) {
    let path = format!("definition/pages/{page}/visuals/{}/mobile.json", v.name);
    let is = |r: &&mut Resource| r.path.replace('\\', "/").eq_ignore_ascii_case(&path);
    let Some(file) = files.iter_mut().find(is) else {
        return;
    };
    let Ok(mut doc) = serde_json::from_slice::<Value>(&file.bytes) else {
        return;
    };
    let mut any = turned && formatting(&mut doc, v, false);
    if mirrored && let Some(p) = doc.get_mut("position").and_then(Value::as_object_mut) {
        let number = |k: &str| p.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
        if let (Some(x), Some(width)) = (number("x"), number("width")) {
            let x = across(PHONE_WIDTH, x, width);
            p.insert("x".into(), crate::visual_props::num_json(x));
            any = true;
        }
    }
    if any && let Ok(text) = serde_json::to_string_pretty(&doc) {
        // the ends of the lines stay those of the file
        let windows = file.bytes.windows(2).any(|w| w == b"\r\n");
        file.bytes = if windows { text.replace('\n', "\r\n") } else { text }.into_bytes();
    }
}
