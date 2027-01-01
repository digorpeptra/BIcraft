//! One property of a generated model or report edited: the diff reports it, unless the edit is of a
//! kind `docs/diff.md` leaves out ("Noise that is never reported"). The other direction, a file read
//! back that shows no change, is checked by each format's own `tests/generated.rs`.

#[path = "../../../testsupport/gen_model.rs"]
mod gen_model;
#[path = "../../../testsupport/gen_report.rs"]
mod gen_report;
#[path = "../../../testsupport/gen_values.rs"]
mod gen_values;

use bicraft_diff::{Input, Options, diff};
use gen_values::Rng;
use serde_json::{Value, json};

/// The JSON pointers of every value under `v` but arrays and objects, and of every property.
fn places(v: &Value, at: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                let at = format!("{at}/{}", k.replace('~', "~0").replace('/', "~1"));
                out.push(at.clone());
                places(x, &at, out);
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                places(x, &format!("{at}/{i}"), out);
            }
        }
        _ => {}
    }
}

/// `v` with the value at `place` changed into another of its kind.
fn edited(v: &Value, place: &str) -> Option<Value> {
    let mut v = v.clone();
    let x = v.pointer_mut(place)?;
    *x = match &*x {
        Value::String(s) => json!(format!("{s} edited")),
        Value::Bool(b) => json!(!b),
        Value::Number(n) => json!(n.as_f64()? + 1.0),
        _ => return None,
    };
    Some(v)
}

/// Edits some values of `project`, each alone, and expects `sees` to tell the two apart.
fn check(project: &Value, noise: &[&str], sees: impl Fn(&Value) -> Option<bool>) -> Result<(), String> {
    let mut all = Vec::new();
    places(project, "", &mut all);
    let mut rng = Rng::new(all.len() as u64 + 1);
    for _ in 0..12.min(all.len()) {
        let place = rng.pick(&all).clone();
        let parts: Vec<&str> = place.split('/').skip(1).collect();
        let tag = matches!(parts.last(), Some(&("lineage_tag" | "lineageTag" | "$schema")));
        if tag || noise.iter().any(|n| left_out(&parts, n)) {
            continue;
        }
        let Some(after) = edited(project, &place) else {
            continue;
        };
        if sees(&after) == Some(false) {
            let before = project.pointer(&place);
            return Err(format!("{place}: {} edited is no change", before.unwrap()));
        }
    }
    Ok(())
}

/// Whether a place is one of `pattern`: its parts, `*` for any one, a last `**` for all below.
fn left_out(parts: &[&str], pattern: &str) -> bool {
    let pattern: Vec<&str> = pattern.split('/').collect();
    let (pattern, below) = match pattern.split_last() {
        Some((&"**", rest)) => (rest, true),
        _ => (pattern.as_slice(), false),
    };
    (parts.len() == pattern.len() || below && parts.len() >= pattern.len())
        && pattern.iter().zip(parts).all(|(p, x)| *p == "*" || p == x)
}

#[test]
fn an_edit_of_a_generated_model_is_seen() {
    // the database's name and id, generated names
    let noise = [
        "name",
        "database_extra/id",
        "extra/name",
        "tables/*/partitions/*/name",
        "relationships/*/name",
    ];
    gen_model::run(400, gen_model::TMDL, |model| {
        let json = serde_json::to_value(model).unwrap();
        check(&json, &noise, |after| {
            let after = serde_json::from_value(after.clone())
                .ok()
                .filter(|m| m != model)?;
            let input = |m| Input {
                model: Some(m),
                ..Input::default()
            };
            Some(
                !diff(&input(model), &input(&after), &Options::default())
                    .changes
                    .is_empty(),
            )
        })
    });
}

#[test]
fn an_edit_of_a_generated_report_is_seen() {
    // versions, ids, state, and what `visual_extra` holds already
    let noise = [
        "active_page",
        "version_extra/**",
        "theme_collection/*/reportVersionAtImport/**",
        "pages/*/name",
        "pages/*/visuals/*/name",
        "pages/*/visuals/*/fields/**",
        "pages/*/visuals/*/filter_config/filters/*/name",
        "pages/*/filter_config/filters/*/name",
        "filter_config/filters/*/name",
        "bookmarks/*/name",
        "bookmarks/*/document/name",
        "pages/*/visuals/*/visual_extra/query/queryState/*/projections/*/queryRef",
        "pages/*/visuals/*/visual_extra/query/queryState/*/projections/*/nativeQueryRef",
        "pages/*/visuals/*/visual_extra/query/queryState/*/projections/*/active",
    ];
    gen_report::run(400, gen_report::PBIR, |report| {
        check(&gen_report::to_json(report), &noise, |after| {
            let mut after = gen_report::from_json(after).filter(|r| r != report)?;
            for (p, before) in after.pages.iter_mut().zip(&report.pages) {
                if p.display_option.as_deref() == Some("DeprecatedDynamic") {
                    // it takes the size of its window
                    (p.width, p.height) = (before.width, before.height);
                }
                for v in &mut p.visuals {
                    v.fields = bicraft_report::query::derive(v.visual_extra.get("query"));
                }
            }
            if after == *report {
                return None;
            }
            let input = |r| Input {
                report: Some(r),
                ..Input::default()
            };
            Some(
                !diff(&input(report), &input(&after), &Options::default())
                    .changes
                    .is_empty(),
            )
        })
    });
}
