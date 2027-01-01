//! What a refusal of memory says to a server's reader held to model roles
//! (`docs/dev/auth.md`, "Values and sizes they are not told"): that there was not enough of it, without
//! a size, a number of rows or a name.
//!
//! The words the refusals are made with name the table and the column that did not fit, how much they take and
//! what the others hold: rows the roles hide are counted in all of them. They serve the author, the caller without
//! roles and the evaluator itself (whether to ask again), so they are kept until the answer leaves, and replaced
//! here: in the errors, and in the reasons an answer holds.
//!
//! Role: sanitize error (server)

use serde_json::Value;

/// Others held the memory: said as such a refusal is (`Refused::is_said_in`), so that it may be asked again.
const FOR_NOW: &str = "there is no memory for this answer now, over the memory limit of this server; ask again \
                       later, or for less at once";
/// It is over what one question may hold: asked again it is refused again.
const AT_ALL: &str =
    "this answer needs more memory than one question may take on this server; ask for less at once";

/// Where the answers hold reasons, by the last word of the name (`totals_reason`). A value of the data is under other
/// names, and is never changed.
const REASONS: &[&str] = &[
    "reason", "why", "error", "message", "note", "notes", "warning", "warnings",
];
/// Deepest JSON searched.
const MAX_DEPTH: usize = 64;

/// `why` for a reader held to roles, when it is a refusal of memory.
fn untold(why: &str) -> Option<&'static str> {
    if [FOR_NOW, AT_ALL].contains(&why) || crate::preview::is_unread_said_in(why) {
        return None;
    }
    if bicraft_mem::Refused::is_said_in(why) || bicraft_mem::Refused::is_of_the_machine(why) {
        return Some(FOR_NOW);
    }
    crate::preview::no_values::is_of_memory(why).then_some(AT_ALL)
}

/// The error `why` of a call, as its caller reads it.
pub(crate) fn error(why: String) -> String {
    if crate::call_scope::served_now().is_none() {
        return why;
    }
    untold(&why).map_or(why, str::to_string)
}

/// The answer or the error of a call, as its caller reads it.
pub(crate) fn answer(result: Result<Value, String>) -> Result<Value, String> {
    match result {
        Ok(mut v) => {
            value(&mut v);
            Ok(v)
        }
        Err(e) => Err(error(e)),
    }
}

/// The reasons `v` holds, as the caller reads them.
pub(crate) fn value(v: &mut Value) {
    if crate::call_scope::served_now().is_some() {
        within(v, false, 0);
    }
}

fn within(v: &mut Value, reason: bool, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let depth = depth.saturating_add(1);
    match v {
        Value::String(s) if reason => {
            if let Some(t) = untold(s) {
                *s = t.to_string();
            }
        }
        Value::Array(items) => {
            for i in items {
                within(i, reason, depth);
            }
        }
        Value::Object(o) => {
            for (k, i) in o.iter_mut() {
                // (an object of an error: its own texts, by their names)
                let last = k.rsplit('_').next().unwrap_or_default();
                within(i, REASONS.contains(&last), depth);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "untold_sizes_tests.rs"]
mod tests;
