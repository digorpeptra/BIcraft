//! One step's change taken out of a session others edited since, or made again in it (`history.rs`,
//! "Several editors"): a three-way merge of the model and the report, refused rather than settled
//! where it would undo or break what somebody else did.
//! Role: merge model report

use std::sync::Arc;

use bicraft_diff::merge::{Conflict, merge_json, merge_live};
use bicraft_model::SemanticModel;
use bicraft_report::{Report, Resource};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::merge_check::{Content, has_error, introduced};

/// Most reasons named in a refusal.
const MAX_NAMED: usize = 10;

type Part<T> = Option<Arc<T>>;

/// Whose version of each thing both sides changed is kept, by its place ([`place`]): the session's own (`true`),
/// the other's; `None`: nobody chose, and it is refused.
pub(crate) type Mine<'c> = &'c dyn Fn(&str) -> Option<bool>;

/// Nothing was chosen.
pub(crate) fn unchosen(_: &str) -> Option<bool> {
    None
}

/// The model `cur` with the change from `from` to `to` made to it.
pub(crate) fn model(
    from: &Part<SemanticModel>,
    to: &Part<SemanticModel>,
    cur: &Part<SemanticModel>,
    mine: Mine<'_>,
) -> Result<Part<SemanticModel>, String> {
    let (Some(from), Some(to), Some(cur)) = (from, to, cur) else {
        return Err(clash("the model"));
    };
    Ok(Some(Arc::new(merge(&**from, &**to, &**cur, mine)?)))
}

/// The report `cur` with the change from `from` to `to` made to it.
pub(crate) fn report(
    from: &Part<Report>,
    to: &Part<Report>,
    cur: &Part<Report>,
    mine: Mine<'_>,
) -> Result<Part<Report>, String> {
    let (Some(from), Some(to), Some(cur)) = (from, to, cur) else {
        return Err(clash("the report"));
    };
    let of_page = |at: &str| mine(at).or_else(|| mine(&in_words(at, cur)));
    let mut out: Report = merge(&**from, &**to, &**cur, &of_page).map_err(|why| in_words(&why, cur))?;
    // the JSON form keeps the sizes of the files only
    out.resources = resources(&from.resources, &to.resources, &cur.resources, mine)?;
    // and none of what the reader noted of the open file's positions
    for page in &mut out.pages {
        if let Some(p) = cur.pages.iter().find(|p| p.name == page.name) {
            page.read_positions = p.read_positions.clone();
        }
    }
    Ok(Some(Arc::new(out)))
}

/// A text the session keeps next to the model (JSON), likewise.
pub(crate) fn text(
    what: &str,
    from: &Option<Arc<str>>,
    to: &Option<Arc<str>>,
    cur: &Option<Arc<str>>,
    mine: Mine<'_>,
) -> Result<Option<Arc<str>>, String> {
    if from == to || cur == to {
        return Ok(cur.clone());
    }
    if from == cur {
        return Ok(to.clone());
    }
    if let (Some(from), Some(to), Some(cur)) = (from, to, cur)
        && let Ok(m) = merge_json(from, cur, to)
        && m.conflicts.is_empty()
    {
        return Ok(Some(m.text.into()));
    }
    match mine(what) {
        Some(true) => Ok(cur.clone()),
        Some(false) => Ok(to.clone()),
        None => Err(clash(what)),
    }
}

/// `Err` when the merged session has a broken reference that neither `cur` nor `to` has: somebody
/// uses what the change takes away or renames.
pub(crate) fn check(
    from: (&Part<SemanticModel>, &Part<Report>),
    cur: (&Part<SemanticModel>, &Part<Report>),
    to: (&Part<SemanticModel>, &Part<Report>),
    merged: (&Part<SemanticModel>, &Part<Report>),
) -> Result<(), String> {
    let content = |(model, report): (&Part<SemanticModel>, &Part<Report>)| Content {
        model: model.as_deref().cloned(),
        report: report.as_deref().cloned(),
    };
    let found = introduced(&content(from), content(cur), content(to), content(merged));
    if !has_error(&found) {
        return Ok(());
    }
    let field = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let named = found
        .iter()
        .filter(|v| field(v, "severity") == "error")
        .map(|v| format!("{} ({})", field(v, "object"), field(v, "message")));
    Err(format!("{BREAKS}{}", some(named.collect())))
}

fn merge<T: Serialize + DeserializeOwned>(from: &T, to: &T, cur: &T, mine: Mine<'_>) -> Result<T, String> {
    let json = |v: &T| serde_json::to_string(v).map_err(|e| e.to_string());
    let m = merge_live(&json(from)?, &json(cur)?, &json(to)?, &|c| {
        mine(&place(c)).map(|m| !m)
    })?;
    if !m.conflicts.is_empty() {
        return Err(clash(&some(m.conflicts.iter().map(place).collect())));
    }
    serde_json::from_str(&m.text).map_err(|e| e.to_string())
}

/// `why`, its pages and visuals named as people see them: `page Overview`, `visual card at 20, 40`.
fn in_words(why: &str, report: &Report) -> String {
    let mut out = why.to_string();
    for p in &report.pages {
        let page = format!("pages[{}]", p.name);
        if !out.contains(&page) {
            continue;
        }
        for v in &p.visuals {
            let kind = v.visual_type.as_deref().unwrap_or("group");
            let (x, y) = (v.position.x.round(), v.position.y.round());
            out = out.replace(
                &format!("{page}.visuals[{}]", v.name),
                &format!("{page}, {kind} at {x}, {y}"),
            );
        }
        out = out.replace(&page, &format!("page `{}`", p.display_name));
    }
    out
}

/// `tables[Sales].measures[Total].expression`.
fn place(c: &Conflict) -> String {
    match c.property.as_str() {
        "" | "object" => c.path.clone(),
        p if c.path.is_empty() => p.to_string(),
        p => format!("{}.{p}", c.path),
    }
}

fn clash(what: &str) -> String {
    format!("{CLASH}{what}")
}

const CLASH: &str = "another editor changed the same thing since: ";
const BREAKS: &str = "it would break what another editor did since: ";

/// A refusal in the words of a file another program changed under the session's unsaved edits
/// (`file.take_changes`).
pub(crate) fn as_file(why: String) -> String {
    if let Some(what) = why.strip_prefix(CLASH) {
        format!("both changed the same thing: {what}")
    } else if let Some(what) = why.strip_prefix(BREAKS) {
        format!("together they would not hold: {what}")
    } else {
        why
    }
}

fn some(mut all: Vec<String>) -> String {
    let more = all.len().saturating_sub(MAX_NAMED);
    all.truncate(MAX_NAMED);
    let mut s = all.join("; ");
    if more > 0 {
        s.push_str(&format!("; and {more} more"));
    }
    s
}

/// The report's files, by path.
fn resources(
    from: &[Resource],
    to: &[Resource],
    cur: &[Resource],
    mine: Mine<'_>,
) -> Result<Vec<Resource>, String> {
    fn at<'r>(list: &'r [Resource], path: &str) -> Option<&'r Resource> {
        list.iter().find(|r| r.path == path)
    }
    let mut out = Vec::with_capacity(cur.len());
    for r in cur {
        let (f, t) = (at(from, &r.path), at(to, &r.path));
        if f == t || Some(r) == t {
            out.push(r.clone());
        } else if f == Some(r) {
            out.extend(t.cloned());
        } else {
            match mine(&r.path) {
                Some(true) => out.push(r.clone()),
                Some(false) => out.extend(t.cloned()),
                None => return Err(clash(&r.path)),
            }
        }
    }
    for r in to {
        if at(cur, &r.path).is_none() && at(from, &r.path) != Some(r) {
            if at(from, &r.path).is_some() {
                match mine(&r.path) {
                    Some(true) => continue,
                    Some(false) => {}
                    None => return Err(clash(&r.path)),
                }
            }
            out.push(r.clone());
        }
    }
    Ok(out)
}
