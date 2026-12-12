//! Edit parameters (Home › Transform data's menu): `parameter.list` reads the model's Power Query
//! parameters with their current values, `parameter.set` writes new current values in one edit.
//! Role: edit parameter value
//!
//! A parameter is a shared M expression `value meta [IsParameterQuery = true, Type = …, List =
//! …]` (docs/formats/parameters.md). Values are typed as `env.apply` types a profile's
//! (`envprofile::typed_values`: the parameter's Type and its list of allowed values) and written
//! through the plan of `sources.rebase` (`sources.rs`), so only the value's literal changes and the
//! rest of the M text stays byte for byte.

use bicraft_data::m::sources::{ParamValue, parameter_info};
use serde_json::{Value, json};

use crate::Session;
use crate::envprofile::typed_values;
use crate::params::{allow, opt_bool};
use crate::sources::{Mappings, commit, parameters, plan, scan};

/// Most values one `parameter.set` takes.
const MAX_VALUES: usize = 1000;
/// The types `parameter.set` writes (as `env.apply` does).
const SETTABLE: [&str; 7] = ["text", "number", "logical", "date", "datetime", "time", "any"];

/// A whole number as JSON when `n` is one (2026, not 2026.0), else the number.
fn number_json(n: f64) -> Option<Value> {
    if !n.is_finite() {
        return None;
    }
    if n.fract() == 0.0
        && n.abs() <= 9_007_199_254_740_992.0
        && let Ok(i) = format!("{n}").parse::<i64>()
    {
        return Some(json!(i));
    }
    serde_json::Number::from_f64(n).map(Value::Number)
}

/// The whole numbers of `#name(a, b, …)`.
fn call_ints(text: &str, name: &str) -> Option<Vec<i64>> {
    let inner = text
        .trim()
        .strip_prefix(name)?
        .trim_start()
        .strip_prefix('(')?
        .strip_suffix(')')?;
    inner.split(',').map(|x| x.trim().parse::<i64>().ok()).collect()
}

/// `#date(…)`, `#datetime(…)`, `#time(…)` as `parameter.set` takes them: `YYYY-MM-DD`,
/// `YYYY-MM-DDTHH:MM:SS`, `HH:MM:SS`.
fn date_text(m: &str) -> Option<String> {
    if let Some(v) = call_ints(m, "#datetime") {
        return match v.as_slice() {
            [y, mo, d, h, mi, s] => Some(format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}")),
            _ => None,
        };
    }
    if let Some(v) = call_ints(m, "#date") {
        return match v.as_slice() {
            [y, mo, d] => Some(format!("{y:04}-{mo:02}-{d:02}")),
            _ => None,
        };
    }
    match call_ints(m, "#time")?.as_slice() {
        [h, mi, s] => Some(format!("{h:02}:{mi:02}:{s:02}")),
        _ => None,
    }
}

/// A parameter's value as `parameter.set` takes it back; `None` for null or a value written
/// otherwise (a duration, fractional seconds, a computed value).
fn plain(v: &ParamValue) -> Option<Value> {
    match v {
        ParamValue::Text(s) => Some(json!(s)),
        ParamValue::Number(n) => number_json(*n),
        ParamValue::Logical(b) => Some(json!(b)),
        ParamValue::Null => None,
        ParamValue::Other(t) => date_text(t).map(Value::String),
    }
}

/// An allowed value of a parameter's `List` (an M text or number literal) as `parameter.set`
/// takes it.
fn allowed_value(m: &str) -> Option<Value> {
    let info = parameter_info(&format!("{m} meta [IsParameterQuery = true]"))?;
    plain(&info.value)
}

/// `parameter.list {}`: the model's parameters.
pub(crate) fn parameter_list(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &[])?;
    let m = crate::commands::model(s)?;
    let sc = scan(m);
    let roles = sc.param_roles();
    let list: Vec<Value> = sc
        .params
        .iter()
        .map(|prm| {
            let e = m.expressions.get(prm.index);
            let m_text = e
                .and_then(|e| e.expression.get(prm.info.value_start..prm.info.value_end))
                .unwrap_or_default();
            let mut v = json!({
                "name": prm.name,
                "type": prm.ty,
                "value": plain(&prm.info.value),
                "m": m_text,
                "editable": SETTABLE.contains(&prm.ty.to_ascii_lowercase().as_str()),
                "description": e.and_then(|e| e.description.clone()),
                "used_as": roles.get(&prm.name).map(|r| r.iter().copied().collect::<Vec<_>>()).unwrap_or_default(),
            });
            if let Some(list) = &prm.info.allowed {
                v["allowed"] = json!(list.iter().filter_map(|a| allowed_value(a)).collect::<Vec<_>>());
            }
            v
        })
        .collect();
    Ok(json!({"parameters": list}))
}

/// `parameter.set {values: {name: value}, dry_run?}`: the new current values, in one edit.
pub(crate) fn parameter_set(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["values", "dry_run"])?;
    let dry_run = opt_bool(p, "dry_run")?.unwrap_or(false);
    let wanted: Vec<(String, Value)> = match p.get("values") {
        None | Some(Value::Null) => {
            return Err("`values` is required: {parameter name: new value}".into());
        }
        Some(Value::Object(o)) if o.is_empty() => {
            return Err("`values` is empty: name at least one parameter".into());
        }
        Some(Value::Object(o)) if o.len() > MAX_VALUES => {
            return Err(format!("`values`: more than {MAX_VALUES} parameters"));
        }
        Some(Value::Object(o)) => o.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Some(_) => return Err("`values` must be an object {parameter name: new value}".into()),
    };
    let m = crate::commands::model(s)?;
    let (vals, errors) = typed_values(&parameters(m), &wanted, "");
    if !errors.is_empty() {
        return Err(format!("no parameter was changed: {}", errors.join("; ")));
    }
    let mut pl = plan(m, &Mappings::default(), &vals);
    // the plan also lists every source left as it is: nothing a parameter edit asked about
    pl.changes.clear();
    pl.unchanged.clear();
    commit(s, &json!({}), pl, dry_run, json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        let mut s = Session::new();
        s.execute("model.new", &json!({"name": "M"})).unwrap();
        for (name, expr) in [
            (
                "Region",
                r#""North" meta [IsParameterQuery = true, List = {"North", "South"}, Type = "Text", IsParameterQueryRequired = true]"#,
            ),
            (
                "Year",
                r#"2025 meta [IsParameterQuery = true, Type = "Number", IsParameterQueryRequired = true]"#,
            ),
            (
                "Start",
                r#"#date(2025, 1, 31) meta [IsParameterQuery = true, Type = "Date", IsParameterQueryRequired = true]"#,
            ),
            (
                "Live",
                r#"true meta [IsParameterQuery = true, Type = "Logical", IsParameterQueryRequired = true]"#,
            ),
            ("Plain", r#"let x = 1 in x"#),
        ] {
            s.execute("expression.add", &json!({"name": name, "expression": expr}))
                .unwrap();
        }
        s
    }

    fn expr(s: &Session, name: &str) -> String {
        s.model
            .as_ref()
            .unwrap()
            .expressions
            .iter()
            .find(|e| e.name == name)
            .unwrap()
            .expression
            .clone()
    }

    #[test]
    fn the_list_gives_values_as_set_takes_them() {
        let s = session();
        let v = parameter_list(&s, &json!({})).unwrap();
        let ps = v["parameters"].as_array().unwrap();
        let names: Vec<&str> = ps.iter().map(|p| p["name"].as_str().unwrap()).collect();
        assert_eq!(
            names,
            ["Region", "Year", "Start", "Live"],
            "a query is not a parameter"
        );
        let by = |n: &str| ps.iter().find(|p| p["name"] == n).unwrap().clone();
        assert_eq!(by("Region")["allowed"], json!(["North", "South"]));
        assert_eq!(by("Year")["value"], json!(2025));
        assert_eq!(by("Start")["value"], json!("2025-01-31"));
        assert_eq!(by("Start")["m"], json!("#date(2025, 1, 31)"));
        assert_eq!(by("Live")["value"], json!(true));
        assert!(ps.iter().all(|p| p["editable"] == true));
    }

    #[test]
    fn set_writes_each_value_in_one_edit_and_keeps_the_rest_of_the_text() {
        let mut s = session();
        // what the list gives back is what set takes
        let out = parameter_set(
            &mut s,
            &json!({"values": {"Region": "South", "Year": 2026, "Start": "2026-02-28", "Live": false}}),
        )
        .unwrap();
        assert_eq!(out["changed"], true);
        assert_eq!(out["parameters"].as_array().unwrap().len(), 4);
        assert!(
            expr(&s, "Region")
                .starts_with(r#""South" meta [IsParameterQuery = true, List = {"North", "South"}"#)
        );
        assert!(expr(&s, "Year").starts_with("2026 meta"));
        assert!(expr(&s, "Start").starts_with("#date(2026, 2, 28) meta"));
        assert!(expr(&s, "Live").starts_with("false meta"));
        // one undo step brings every value back
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(expr(&s, "Region").starts_with(r#""North" meta"#));
        assert!(expr(&s, "Year").starts_with("2025 meta"));
    }

    #[test]
    fn a_bad_value_changes_nothing() {
        let mut s = session();
        for (values, why) in [
            (json!({"Region": "East"}), "allowed values"),
            (json!({"Year": "2026"}), "a number"),
            (json!({"Start": "2026-02-30"}), "YYYY-MM-DD"),
            (json!({"Plain": 1}), "not a parameter"),
            (json!({"Year": 2026, "Nope": 1}), "Nope"),
        ] {
            let e = parameter_set(&mut s, &json!({"values": values})).unwrap_err();
            assert!(e.contains(why), "{e}");
            assert!(expr(&s, "Year").starts_with("2025 meta"), "{e}");
        }
        assert!(parameter_set(&mut s, &json!({"values": {}})).is_err());
        assert!(parameter_set(&mut s, &json!({})).is_err());
    }

    #[test]
    fn dry_run_previews() {
        let mut s = session();
        let out = parameter_set(&mut s, &json!({"values": {"Year": 2030}, "dry_run": true})).unwrap();
        assert_eq!(out["parameters"][0]["m_after"], "2030");
        assert!(expr(&s, "Year").starts_with("2025 meta"));
    }
}
