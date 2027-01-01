//! Which of BIcraft's own visuals say of every row of their result what they draw (G546): a histogram, a box plot, a
//! Marimekko chart and a Line / Area+ (`bicraft_render::whole`, `data.whole`). Power BI gives a visual 30,000 rows; here the
//! figures of one with more are of them all.
//! Role: evaluate visual value statistics

use bicraft_render::bvis::histogram;
use bicraft_render::whole::{self, Asked, KEY};

use super::*;

/// What `v` reads of every row; `None`: it is none of those, or its values are worked out after the evaluation.
pub(crate) fn asked(v: &Visual) -> Option<Asked> {
    let kind = v.visual_type.as_deref()?;
    let at = |role: &str| v.fields.iter().position(|b| b.role.eq_ignore_ascii_case(role));
    let later = || {
        v.fields.iter().any(|b| b.show_as.is_some())
            || viscalc::split(v).is_some_and(|s| s.has_calculations())
    };
    if let Some(d) = crate::bvis::def_of_type(kind) {
        let asked = match d.kind {
            "histogram" => {
                let options = crate::bvis::options_of(d, v);
                let n = |k: &str| {
                    let n = options.pointer(&format!("/bins/{k}")).and_then(Value::as_f64);
                    n.filter(|n| n.is_finite())
                };
                let most = histogram::MAX_BINS as f64;
                Asked::Histogram {
                    value: at("values")?,
                    weight: at("frequency"),
                    count: n("count").unwrap_or(10.0).clamp(1.0, most) as usize,
                    size: n("size").unwrap_or(0.0).clamp(0.0, 1e15),
                }
            }
            "box_plot" => Asked::BoxPlot {
                category: at("category"),
                value: at("value")?,
            },
            _ => return None,
        };
        return (!later()).then_some(asked);
    }
    let d = crate::chart_pack::find(kind)?;
    let asked = match d.kind {
        "mekko" => Asked::Grid {
            across: at("category")?,
            series: at("series"),
            values: vec![Some(at("value")?)],
            events: None,
            stacked: true,
            mekko: true,
        },
        "linearea" => Asked::Grid {
            across: at("axis")?,
            series: at("series"),
            values: vec![Some(at("value")?), at("value2")],
            events: at("events"),
            stacked: crate::chart_pack::options(d, v).get("stacked") == Some(&Value::Bool(true)),
            mekko: false,
        },
        _ => return None,
    };
    (!later()).then_some(asked)
}

/// What the data of `v` depends on beside its fields and filters: what it reads of every row.
pub(super) fn key(v: &Visual) -> String {
    asked(v).map(|a| format!("{a:?}")).unwrap_or_default()
}

/// Whether the data `d` tells of every row, and gives some of them.
pub(crate) fn is_told(d: &Value) -> bool {
    d.get(KEY).is_some_and(Value::is_object)
}

/// Lights in `data`, the data of visual `v` of page `page`, the part that a selection in another visual keeps of each of its
/// rows: of every row of `lit`, the report of the highlighted part. What could not be computed is said, as of any highlight.
pub(crate) fn light(s: &Session, lit: &Report, (page, v): (&str, &str), data: &mut Value) {
    let made = scatter::every_row(s, lit, (page, v)).and_then(|(v, some)| {
        let a = asked(&v).ok_or("the visual is another one")?;
        let told = data.get(KEY).unwrap_or(&Value::Null);
        let given = data.get("rows").and_then(Value::as_array);
        let given = given.map(Vec::as_slice).unwrap_or_default();
        Ok(whole::lit(&a, told, given, &some, v.fields.len()))
    });
    let Some(o) = data.as_object_mut() else { return };
    match made {
        Ok(rows) => {
            o.insert("highlights".into(), Value::Array(rows));
        }
        Err(why) => {
            said::put(o, Lacks::Highlight, &why);
            o.insert("highlights_reason".into(), json!(why));
        }
    }
}
