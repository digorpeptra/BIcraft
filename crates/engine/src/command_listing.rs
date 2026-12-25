//! What `list_commands` answers: a list short enough for an agent to read, and the whole entries
//! on request. The MCP tool and `bicraft-cli commands` give the same answer.
//!
//! Role: describe command
//!
//! - Without a filter: every command's id and button label.
//! - With a filter: the commands whose id or label holds each of its words, those named by their
//!   id first, with their parameters while they fit in [`PARAMS_BUDGET`]; the rest without them.
//! - With a filter no id or label holds: the commands whose parameters hold its words.
//! - `detail: true`: whole entries (parameters, button, form, needs), in the table's order.

use serde_json::{Map, Value, json};

use crate::CommandInfo;

/// Bytes of labels and parameters given in one filtered answer before entries are shortened.
const PARAMS_BUDGET: usize = 8_000;

/// `text` with the separators of command ids as spaces, in lower case.
fn plain(text: &str) -> String {
    text.to_lowercase().replace(['.', '_', '-'], " ")
}

/// Whether a command matches `filter`: the text as it is in the id or the label, or, for a filter
/// of several words, each of them there in any order (part of an id is looked for as it is).
pub(crate) fn matches(id: &str, label: &str, filter: &str) -> bool {
    let f = filter.to_lowercase();
    if id.contains(&f) || label.to_lowercase().contains(&f) {
        return true;
    }
    let text = format!("{} {}", plain(id), plain(label));
    f.split_whitespace().count() > 1 && plain(&f).split_whitespace().all(|w| text.contains(w))
}

/// Whether a command's parameters, id and label hold every word of `filter`, for a filter no id or
/// label matches (`many`, `overlap`, `distinct rows`).
pub(crate) fn describes(id: &str, label: &str, params: &str, filter: &str) -> bool {
    let text = format!("{id} {label} {params}").to_lowercase();
    // at the start of a word: `slow` is not in `allow`
    let starts = |w: &str| {
        text.match_indices(w).any(|(at, _)| {
            text.get(..at)
                .and_then(|t| t.chars().next_back())
                .is_none_or(|c| !c.is_alphanumeric())
        })
    };
    let words = filter.to_lowercase();
    words.split_whitespace().next().is_some() && words.split_whitespace().all(starts)
}

/// `text` with each run of white space as one space (a parameters' text is wrapped in the source).
fn one_spaced(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 0: the id is the filter; 1: the id holds it; 2: the id holds its words; 3: the label does.
fn rank(id: &str, filter: &str) -> u8 {
    let f = filter.trim().to_lowercase();
    if id == f {
        0
    } else if id.contains(&f) {
        1
    } else if plain(&f).split_whitespace().all(|w| plain(id).contains(w)) {
        2
    } else {
        3
    }
}

/// The answer of `list_commands` for the commands `found` (already filtered by `filter`).
pub fn command_listing(mut found: Vec<CommandInfo>, filter: Option<&str>, detail: bool) -> Value {
    if detail {
        return json!({"commands": found});
    }
    let Some(filter) = filter.filter(|f| !f.trim().is_empty()) else {
        let list: Vec<Value> = found
            .iter()
            .map(|c| json!({"id": c.id, "label": c.place.label}))
            .collect();
        return json!({
            "commands": list,
            "next": "pass `filter` (words of the id or the label, e.g. \"date table\") for the parameters",
        });
    };
    if found.is_empty() {
        return json!({
            "commands": [],
            "next": format!("no command matches `{filter}`: use fewer or other words, or no filter for every id"),
        });
    }
    found.sort_by_key(|c| rank(c.id, filter));
    let (mut used, mut short) = (0usize, 0usize);
    let mut list = Vec::with_capacity(found.len());
    for c in &found {
        let mut o = Map::new();
        o.insert("id".into(), json!(c.id));
        let size = c.label.len().saturating_add(c.params.len());
        // an id as the filter, or a single match, gives the parameters however long they are
        if found.len() == 1 || rank(c.id, filter) == 0 || used.saturating_add(size) <= PARAMS_BUDGET {
            used = used.saturating_add(size);
            o.insert("label".into(), json!(c.label));
            o.insert("params".into(), json!(one_spaced(c.params)));
            if let Some(why) = &c.disabled_reason {
                o.insert("disabled_reason".into(), json!(why));
            }
            if let Some(why) = c.not_undone {
                o.insert("not_undone".into(), json!(why));
            }
        } else {
            short = short.saturating_add(1);
            // the whole label: it is what the filter matched
            o.insert("label".into(), json!(c.label));
        }
        list.push(Value::Object(o));
    }
    let mut out = json!({"commands": list});
    if short > 0
        && let Some(o) = out.as_object_mut()
    {
        o.insert(
            "next".into(),
            json!(format!(
                "{short} commands are listed without their parameters: pass one's id as `filter`"
            )),
        );
    }
    out
}
