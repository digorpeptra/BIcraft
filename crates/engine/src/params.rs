//! Typed access to a command's JSON parameters. Wrong types are errors, never silently ignored, so
//! an agent's typo (`formatstring`, `"hidden": "yes"`) is reported instead of dropped.

use std::borrow::Cow;

use serde_json::Value;

/// The parameters without `key` (for code that checks its own allowed keys).
pub(crate) fn without(p: &Value, key: &str) -> Value {
    match p {
        Value::Object(o) if o.contains_key(key) => {
            let mut o = o.clone();
            o.remove(key);
            Value::Object(o)
        }
        other => other.clone(),
    }
}

/// Rejects parameters that are not an object (`null` counts as `{}`) and keys not in `allowed`.
pub(crate) fn allow(params: &Value, allowed: &[&str]) -> Result<(), String> {
    let obj = match params {
        Value::Null => return Ok(()),
        Value::Object(o) => o,
        _ if allowed.is_empty() => return Err("a JSON object is expected here: {}".into()),
        _ => {
            return Err(format!(
                "a JSON object is expected here, {{{}}}",
                allowed.join(", ")
            ));
        }
    };
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            let expected = if allowed.is_empty() {
                "none".to_string()
            } else {
                allowed.join(", ")
            };
            return Err(format!("unknown parameter `{key}` (expected: {expected})"));
        }
    }
    Ok(())
}

pub(crate) fn str_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, String> {
    match params.get(key) {
        Some(Value::String(s)) => Ok(s),
        None | Some(Value::Null) => Err(format!("missing string parameter `{key}`")),
        Some(_) => Err(format!("parameter `{key}` must be a string")),
    }
}

/// An optional string; `null` counts as absent.
pub(crate) fn opt_str<'a>(params: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("parameter `{key}` must be a string")),
    }
}

/// [`opt_str`] of a text an object has or has not (a description, a display folder, a format string):
/// `""` is none, as for [`change_str`] and in the files.
pub(crate) fn opt_text<'a>(params: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    Ok(opt_str(params, key)?.filter(|s| !s.is_empty()))
}

pub(crate) fn opt_bool(params: &Value, key: &str) -> Result<Option<bool>, String> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("parameter `{key}` must be true or false")),
    }
}

/// For `*.set` commands: absent → `None` (unchanged), `null` or `""` → `Some(None)` (cleared),
/// a string → `Some(Some(s))` (set).
pub(crate) fn change_str(params: &Value, key: &str) -> Result<Option<Option<String>>, String> {
    match params.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) if s.is_empty() => Ok(Some(None)),
        Some(Value::String(s)) => Ok(Some(Some(s.clone()))),
        Some(_) => Err(format!("parameter `{key}` must be a string or null")),
    }
}

pub(crate) fn force(params: &Value) -> Result<bool, String> {
    Ok(opt_bool(params, "force")?.unwrap_or(false))
}

/// `p` with its `expression` laid out as `dax.format {style: formula}` does when `format_dax` is true: the
/// formula bar's option to format a formula as it is saved. A formula that cannot be read stays as written.
pub(crate) fn formatted(p: &Value) -> Result<Cow<'_, Value>, String> {
    if p.get("format_dax").is_none() {
        return Ok(Cow::Borrowed(p));
    }
    let on = opt_bool(p, "format_dax")?.unwrap_or(false);
    let mut p = p.clone();
    if let Some(o) = p.as_object_mut() {
        o.remove("format_dax");
        if on && let Some(Value::String(dax)) = o.get_mut("expression") {
            let opts = bicraft_dax::FormatOptions {
                max_width: 100,
                indent: 4,
                style: bicraft_dax::format::Style::Formula,
            };
            if let Ok(out) = bicraft_dax::format_dax(dax, &opts) {
                *dax = out;
            }
        }
    }
    Ok(Cow::Owned(p))
}

/// `p` without its `expected_expression`, the text an editor wrote its new one from: refused when the
/// object (`what`) has another one `now`, which the new text would replace unseen. `None`: there is
/// no such object, which the command says itself. A null one is none.
pub(crate) fn unless_changed<'p>(
    p: &'p Value,
    what: &str,
    now: impl FnOnce() -> Option<String>,
) -> Result<Cow<'p, Value>, String> {
    let expected = opt_str(p, "expected_expression")?;
    if p.get("expected_expression").is_none() {
        return Ok(Cow::Borrowed(p));
    }
    let same = |a: &str, b: &str| {
        let lines = |s: &str| s.replace("\r\n", "\n");
        lines(a.trim()) == lines(b.trim())
    };
    if let Some(expected) = expected
        && now().is_some_and(|now| !same(&now, expected))
    {
        return Err(format!(
            "{what} changed since it was read (expected_expression): nothing was changed, read it again"
        ));
    }
    let mut p = p.clone();
    if let Some(o) = p.as_object_mut() {
        o.remove("expected_expression");
    }
    Ok(Cow::Owned(p))
}
