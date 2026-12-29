//! Why a visual has no values, as a code its drawings word in the reader's language (`data.cause`,
//! docs/view-snapshot.md; the words: `bicraft_render::without`), and what the answer of a command that
//! draws pages says of such visuals before anything else.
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
/// nothing here tells: the reason alone is then shown.
pub(crate) fn tell(d: &mut Value) {
    let text = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or_default();
    // (an error of DAX's is in `error`, with the measure that gives it)
    if d.get("cause").is_some() || d.get("error").is_some_and(Value::is_object) {
        return;
    }
    if let Some(cause) = cause(text("status"), text("reason"))
        && let Some(o) = d.as_object_mut()
    {
        o.insert("cause".into(), json!(cause));
    }
}

fn cause(status: &str, why: &str) -> Option<&'static str> {
    let says = |parts: &[&str]| parts.iter().any(|p| why.contains(p));
    Some(match status {
        "ok" | "" => return None,
        "pending" if says(&["paused"]) => "paused",
        "pending" => "reading",
        _ if bicraft_mem::Refused::is_of_the_machine(why) => "memory_machine",
        _ if bicraft_mem::Refused::is_said_in(why)
            || says(&[
                general::NO_ROOM,
                "more memory than",
                "over the memory budget",
                "over what the memory budget",
            ]) =>
        {
            "memory"
        }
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
/// visuals), how many visuals show no value for want of their data, and which, among its warnings.
pub(crate) fn say_first(answer: Value, drawn: &[(&str, &[VisualNote])]) -> Value {
    let lacks = |v: &VisualNote| matches!(v.status, "error" | "pending" | "no_data");
    let all = || {
        let of = |(page, l): &(&str, &[VisualNote])| -> Vec<String> {
            l.iter()
                .filter(|v| lacks(v))
                .map(|v| {
                    let why = v.note.as_deref().unwrap_or(v.status);
                    let why = bicraft_render::clip(why, 200);
                    format!("{page} / {} ({}): {why}", v.name, v.visual_type)
                })
                .collect()
        };
        drawn.iter().flat_map(of)
    };
    let n = all().count();
    let Value::Object(mut rest) = answer else {
        return answer;
    };
    if n == 0 {
        return Value::Object(rest);
    }
    let of: usize = drawn.iter().map(|p| p.1.len()).sum();
    let mut said = format!(
        "{n} of {of} visual(s) show no value, and say why in its place: {}",
        all().take(NAMED).collect::<Vec<_>>().join("; ")
    );
    if n > NAMED {
        said.push_str(&format!("; … and {} more", n - NAMED));
    }
    let mut warnings = vec![json!(said)];
    if let Some(Value::Array(l)) = rest.shift_remove("warnings") {
        warnings.extend(l);
    }
    let mut out = serde_json::Map::new();
    out.insert("visuals_not_shown".into(), json!(n));
    out.insert("warnings".into(), Value::Array(warnings));
    out.append(&mut rest);
    Value::Object(out)
}
