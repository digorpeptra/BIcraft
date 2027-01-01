//! Why a visual has no values, as a code its drawings word in the reader's language (`data.cause`,
//! docs/dev/interface.md, "Data states, and why there are no values"; the words: `bicraft_render::without`), and
//! what the answer of a command that
//! draws pages says before anything else: those visuals, and those shown without some of their filters.
//! Role: describe error

use bicraft_render::VisualNote;
use serde_json::{Value, json};

use super::general;

/// The visuals named in the answer of a command.
const NAMED: usize = 5;

/// Marks `d` as the data of a visual whose reader's roles cannot be applied.
pub(super) fn of_roles(mut d: Value) -> Value {
    d["cause"] = json!("roles");
    d
}

/// Says in `d`, a visual's data without values, why it has none, unless it is said already or
/// nothing here tells: the reason alone is then shown. `refresh`: what the last refresh failed by
/// ([`of_refresh`]), which is why there are no data yet.
pub(crate) fn tell(d: &mut Value, refresh: Option<&'static str>) {
    let text = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or_default();
    // (an error of DAX's is in `error`, with the measure that gives it)
    if d.get("cause").is_some() || d.get("error").is_some_and(Value::is_object) {
        return;
    }
    if let Some(cause) = cause(text("status"), text("reason"))
        && let Some(o) = d.as_object_mut()
    {
        let cause = refresh.filter(|_| cause == "no_data").unwrap_or(cause);
        o.insert("cause".into(), json!(cause));
    }
}

/// Whether `why` says that a question needed more memory than it may have.
pub(crate) fn is_of_memory(why: &str) -> bool {
    [
        general::NO_ROOM,
        "more memory than",
        "over the memory budget",
        "over what the memory budget",
    ]
    .iter()
    .any(|p| why.contains(p))
}

/// The cause of the visuals without data after a refresh that loaded nothing with the error `e`; `None`
/// when it was cancelled, or never started. The drawings name no path: who reads the report may not know it.
pub(crate) fn of_refresh(e: &str) -> Option<&'static str> {
    if !e.contains("nothing was refreshed") || e.contains(crate::CANCELLED) {
        return None;
    }
    Some(match e.contains(bicraft_data::NO_SUCH_FILE) {
        true => "refresh_file",
        false => "refresh_failed",
    })
}

fn cause(status: &str, why: &str) -> Option<&'static str> {
    let says = |parts: &[&str]| parts.iter().any(|p| why.contains(p));
    Some(match status {
        "ok" | "" => return None,
        "pending" if says(&["paused"]) => "paused",
        "pending" => "reading",
        _ if bicraft_mem::Refused::is_of_the_machine(why) => "memory_machine",
        _ if bicraft_mem::Refused::is_said_in(why) || is_of_memory(why) => "memory",
        _ if says(&[general::TIME_CAP, general::WORK_CAP]) => "time",
        _ if says(&[crate::CANCELLED]) => "cancelled",
        _ if why == crate::refusal::FAULT_IN_VIEW => "fault",
        _ if says(&[
            "(object-level security)",
            "unknown column",
            "unknown measure",
            "is not in the model",
        ]) =>
        {
            "field"
        }
        _ if says(&["DirectQuery"]) => "source",
        "unavailable" => "no_data",
        _ if says(&[general::query::DATA_UNAVAILABLE]) => "no_data",
        "unsupported" => "unsupported",
        _ => return None,
    })
}

/// Puts first in `answer`, that of a command whose pages hold `drawn` (each page's name and its
/// visuals), how many visuals show no value for want of their data and how many show figures without some
/// of their filters, and which, among its warnings.
pub(crate) fn say_first(answer: Value, drawn: &[(&str, &[VisualNote])]) -> Value {
    let lacks = |v: &VisualNote| matches!(v.status, "error" | "pending" | "no_data");
    let empty = named(drawn, |v| lacks(v).then(|| v.note.as_deref().unwrap_or(v.status)));
    let unfiltered = named(drawn, |v| v.unfiltered.as_deref());
    let Value::Object(mut rest) = answer else {
        return answer;
    };
    let of: usize = drawn.iter().map(|p| p.1.len()).sum();
    let mut out = serde_json::Map::new();
    let mut warnings = Vec::new();
    for (key, says, (n, which)) in [
        (
            "visuals_not_shown",
            "show no value, and say why in its place",
            empty,
        ),
        (
            "visuals_filters_ignored",
            "show their figures without a filter that could not be read",
            unfiltered,
        ),
    ] {
        if n > 0 {
            out.insert(key.into(), json!(n));
            warnings.push(json!(format!("{n} of {of} visual(s) {says}: {which}")));
        }
    }
    if warnings.is_empty() {
        return Value::Object(rest);
    }
    if let Some(Value::Array(l)) = rest.shift_remove("warnings") {
        warnings.extend(l);
    }
    out.insert("warnings".into(), Value::Array(warnings));
    out.append(&mut rest);
    Value::Object(out)
}

/// How many of the visuals `drawn` have a reason `why`, and the first of them by name, each with its own.
fn named<'n>(
    drawn: &[(&str, &'n [VisualNote])],
    why: impl Fn(&'n VisualNote) -> Option<&'n str>,
) -> (usize, String) {
    let mut n = 0usize;
    let mut which = Vec::new();
    for (page, visuals) in drawn {
        for v in *visuals {
            let Some(why) = why(v) else { continue };
            n = n.saturating_add(1);
            if which.len() < NAMED {
                let why = bicraft_render::clip(why, 200);
                which.push(format!("{page} / {} ({}): {why}", v.name, v.visual_type));
            }
        }
    }
    let mut which = which.join("; ");
    if n > NAMED {
        which.push_str(&format!("; … and {} more", n - NAMED));
    }
    (n, which)
}
