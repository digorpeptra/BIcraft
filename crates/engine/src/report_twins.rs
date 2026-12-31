//! Two pages of a report, or two visuals of a page, whose internal names macOS or Windows takes for one folder
//! (`STRASSE` and `straße`, G840): such a report opens where they are two, and no save writes it. `report.repair`
//! gives the second one another name, and what names it follows: the active page, the bookmarks, the interactions,
//! the groups, the actions of buttons, the phone layout's files.
//!
//! Role: rename page visual

use std::collections::HashSet;
use std::sync::Arc;

use bicraft_env::names;
use bicraft_report::{Page, Properties, Report};
use serde_json::{Value, json};

/// Deepest JSON followed.
const MAX_DEPTH: usize = 64;

/// The indexes of the names one system takes for an earlier one's, each with a name of its own.
fn twins<'a>(all: impl Iterator<Item = &'a str>) -> Vec<(usize, String)> {
    let all: Vec<&str> = all.collect();
    let mut taken: HashSet<String> = all.iter().map(|n| names::key(n)).collect();
    let mut met = HashSet::new();
    let mut out = Vec::new();
    for (i, name) in all.iter().enumerate() {
        if met.insert(names::key(name)) {
            continue;
        }
        let new = (2u32..).map(|n| format!("{name}_{n}"));
        if let Some(new) = new
            .take(all.len().saturating_add(1))
            .find(|n| taken.insert(names::key(n)))
        {
            met.insert(names::key(&new));
            out.push((i, new));
        }
    }
    out
}

fn of_pages(r: &Report) -> Vec<(usize, String)> {
    twins(r.pages.iter().map(|p| p.name.as_str()))
}

fn of_visuals(page: &Page) -> Vec<(usize, String)> {
    twins(page.visuals.iter().map(|v| v.name.as_str()))
}

/// `report.validate` errors: the names no save can write.
pub(crate) fn validation_issues(r: &Report) -> Vec<(bool, Value, String)> {
    let said = |what: &str, name: &str| {
        format!(
            "the {what} `{name}` has the internal name of another one for macOS or Windows, which keep one folder \
             for both: the report cannot be saved; run report.repair to give it another name"
        )
    };
    let mut out = Vec::new();
    for (i, _) in of_pages(r) {
        if let Some(p) = r.pages.get(i) {
            out.push((true, json!({"page": p.display_name}), said("page", &p.name)));
        }
    }
    for p in &r.pages {
        for v in of_visuals(p).iter().filter_map(|(i, _)| p.visuals.get(*i)) {
            let at = json!({"page": p.display_name, "visual": v.name});
            out.push((true, at, said("visual", &v.name)));
        }
    }
    out
}

/// `name` and its references become `new` in `v`: the texts and the keys that are the name whole, bare or as a text
/// of a formatting expression. What people read (`displayName`) stays.
fn follow(v: &mut Value, name: &str, new: &str, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let deeper = depth.saturating_add(1);
    match v {
        Value::String(s) if s == name => *s = new.to_string(),
        Value::String(s) if *s == quoted(name) => *s = quoted(new),
        Value::Array(a) => a.iter_mut().for_each(|v| follow(v, name, new, deeper)),
        Value::Object(o) => follow_in(o, name, new, deeper),
        _ => {}
    }
}

fn quoted(name: &str) -> String {
    format!("'{}'", name.replace('\'', "''"))
}

fn follow_in(o: &mut Properties, name: &str, new: &str, depth: usize) {
    for (_, v) in o.iter_mut().filter(|(k, _)| *k != "displayName") {
        follow(v, name, new, depth);
    }
    if o.contains_key(name) {
        // (in its place: the order is the file's)
        let all = std::mem::take(o);
        o.extend(
            all.into_iter()
                .map(|(k, v)| (if k == name { new.to_string() } else { k }, v)),
        );
    }
}

/// The files kept by their path beside the pages (the phone layout).
fn move_files(r: &mut Report, from: &str, to: &str) {
    for f in &mut r.resources {
        if let Some(rest) = f.path.strip_prefix(from) {
            f.path = format!("{to}{rest}");
        }
    }
}

fn rename_page(r: &mut Report, i: usize, new: &str) -> Option<Value> {
    let page = r.pages.get_mut(i)?;
    let old = std::mem::replace(&mut page.name, new.to_string());
    let said = json!({"page": page.display_name, "kind": "one_folder", "renamed": {"from": old, "to": new}});
    if r.active_page.as_deref() == Some(&old) {
        r.active_page = Some(new.to_string());
    }
    follow_in(&mut r.extra, &old, new, 0);
    follow_in(&mut r.pages_extra, &old, new, 0);
    for p in &mut r.pages {
        follow_in(&mut p.extra, &old, new, 0);
        for v in &mut p.visuals {
            follow_in(&mut v.extra, &old, new, 0);
            follow_in(&mut v.visual_extra, &old, new, 0);
        }
    }
    for b in &mut r.bookmarks {
        follow(Arc::make_mut(&mut b.document), &old, new, 0);
    }
    let dir = |name: &str| format!("definition/pages/{name}/");
    move_files(r, &dir(&old), &dir(new));
    Some(said)
}

fn rename_visual(r: &mut Report, page: usize, i: usize, new: &str) -> Option<Value> {
    let p = r.pages.get_mut(page)?;
    let old = std::mem::replace(&mut p.visuals.get_mut(i)?.name, new.to_string());
    let said = json!({"page": p.display_name, "visual": new, "kind": "one_folder",
                      "renamed": {"from": old, "to": new}});
    for v in &mut p.visuals {
        if v.parent_group.as_deref() == Some(&old) {
            v.parent_group = Some(new.to_string());
        }
    }
    follow_in(&mut p.extra, &old, new, 0);
    let of_page = p.name.clone();
    for b in &mut r.bookmarks {
        let state = "/explorationState";
        let text = |at: &str| b.document.pointer(at).and_then(Value::as_str);
        // (the visuals a bookmark is for are those of the page it opens)
        let opens = text(&format!("{state}/activeSection")) == Some(&of_page);
        let document = Arc::make_mut(&mut b.document);
        let sections = document.pointer_mut(&format!("{state}/sections"));
        if let Some(section) = sections.and_then(|s| s.get_mut(&of_page)) {
            follow(section, &old, new, 0);
        }
        if let Some(options) = document.get_mut("options").filter(|_| opens) {
            follow(options, &old, new, 0);
        }
    }
    let dir = |name: &str| format!("definition/pages/{of_page}/visuals/{name}/");
    move_files(r, &dir(&old), &dir(new));
    Some(said)
}

/// Gives the second page, or visual, of one folder another name; what was done, as `report.repair` says it.
pub(crate) fn repair(r: &mut Report) -> Vec<Value> {
    let mut done = Vec::new();
    for (i, new) in of_pages(r) {
        done.extend(rename_page(r, i, &new));
    }
    for page in 0..r.pages.len() {
        let visuals = r.pages.get(page).map(of_visuals).unwrap_or_default();
        for (i, new) in visuals {
            done.extend(rename_visual(r, page, i, &new));
        }
    }
    done
}
