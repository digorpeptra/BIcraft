//! The measure-bound texts of a page asked together (G271): a text box, a title or a button whose filters are those
//! of another one asks its measures of the same rows, so that one question over the measures of them all answers each.
//! What it gives is cut into the answers the visuals have by themselves and kept under their own keys, where
//! [`super::report_bound`] finds them; a question that fails, for one measure among them, leaves each to be asked alone.
//!
//! Role: evaluate measure (import-mode)

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use bicraft_report::{FieldRef, Page, Report, Visual};
use serde_json::{Value, json};

use super::filters::Applied;
use super::{PreviewLimits, answers, bound_key, compute, filters, is_value_filter, moment};
use crate::Session;

/// Most measures of one question.
const MOST: usize = 60;
/// What an answer of one row may hold to be cut: anything else is asked alone.
const KNOWN: [&str; 6] = ["status", "columns", "rows", "truncated", "total_rows", "formats"];

/// A visual's bound measures: the visual that asks them alone, and the key of its answer.
struct Asked {
    visual: Visual,
    key: u64,
}

/// Asks together what the visuals of `page` bind, for those not answered yet.
#[allow(clippy::too_many_arguments)]
pub(super) fn ask(
    s: &Session,
    st: &mut answers::Asker<'_>,
    report: &Report,
    page: &Page,
    visuals: usize,
    limits: &PreviewLimits,
    (clock, moments): (u64, &moment::Moments),
    until: Instant,
) {
    let mut groups: BTreeMap<(u64, u64), (Applied, Vec<Asked>)> = BTreeMap::new();
    for v in page.visuals.iter().take(visuals) {
        let bound = crate::bound_values::fields_shown(report, &page.name, v);
        if bound.is_empty() || filters::is_slicer(v) {
            continue;
        }
        let visual = crate::bound_values::synthetic(v, &bound);
        let applied = filters::collect(report, page, &visual, limits.now);
        if applied.items.iter().any(is_value_filter) {
            continue;
        }
        let clock = moments.clock(s, &visual, moments.clock(s, v, clock, limits), limits);
        let key = bound_key(st.data(), &visual, &applied, clock);
        if st.kept(key) {
            continue;
        }
        let of = (applied.hash, clock);
        let group = groups.entry(of).or_insert_with(|| (applied, Vec::new()));
        group.1.push(Asked { visual, key });
    }
    for (applied, all) in groups.into_values().filter(|(_, all)| all.len() > 1) {
        if Instant::now() >= until || s.is_cancelled() {
            return;
        }
        together(s, st, &applied, all, limits);
    }
}

fn together(
    s: &Session,
    st: &mut answers::Asker<'_>,
    applied: &Applied,
    mut all: Vec<Asked>,
    limits: &PreviewLimits,
) {
    let mut fields: Vec<FieldRef> = Vec::new();
    all.retain(|a| {
        let new: Vec<&FieldRef> = a.visual.fields.iter().map(|b| &b.field).collect();
        let more = new.iter().filter(|f| !fields.contains(f)).count();
        let fits = fields.len().saturating_add(more) <= MOST;
        if fits {
            for f in new {
                if !fields.contains(f) {
                    fields.push(f.clone());
                }
            }
        }
        fits
    });
    let Some(mut one) = all.first().filter(|_| all.len() > 1).map(|a| a.visual.clone()) else {
        return;
    };
    let Some(binding) = one.fields.first().cloned() else {
        return;
    };
    one.fields = fields
        .iter()
        .map(|f| bicraft_report::FieldBinding {
            field: f.clone(),
            ..binding.clone()
        })
        .collect();
    let answer = catch_unwind(AssertUnwindSafe(|| {
        st.evaluate(None, &one, applied, |state| {
            compute(s, state, &one, applied, limits)
        })
    }));
    let Ok(answer) = answer else { return };
    if s.is_cancelled() {
        return;
    }
    for a in &all {
        let places: Option<Vec<usize>> = a
            .visual
            .fields
            .iter()
            .map(|b| fields.iter().position(|f| *f == b.field))
            .collect();
        if let Some(d) = places.and_then(|p| cut(&answer, &p)) {
            st.keep(a.key, &d);
        }
    }
}

/// The answer of the measures at `places` among those of `all`; `None`: it is not one row, or says more than its
/// values.
fn cut(all: &Value, places: &[usize]) -> Option<Value> {
    let o = all.as_object()?;
    let ok = o.get("status").and_then(Value::as_str) == Some("ok");
    if !ok || !o.keys().all(|k| KNOWN.contains(&k.as_str())) {
        return None;
    }
    let columns = o.get("columns")?.as_array()?;
    let [row] = o.get("rows")?.as_array()?.as_slice() else {
        return None;
    };
    let row = row.as_array()?;
    let of =
        |list: &[Value]| -> Option<Vec<Value>> { places.iter().map(|i| list.get(*i).cloned()).collect() };
    let mut out = o.clone();
    out.insert("columns".into(), Value::Array(of(columns)?));
    out.insert("rows".into(), json!([of(row)?]));
    if o.contains_key("formats") {
        // (each value's own format, written anew for those kept)
        let mut texts: Vec<&str> = Vec::new();
        let mut own = Vec::new();
        for (c, from) in places.iter().enumerate() {
            let Some(text) = super::own_format(all, 0, *from) else {
                continue;
            };
            let at = texts.iter().position(|t| *t == text).unwrap_or_else(|| {
                texts.push(text);
                texts.len() - 1
            });
            own.push(json!({"c": c, "rows": [at]}));
        }
        if own.is_empty() {
            out.remove("formats");
        } else {
            out.insert("formats".into(), json!({"columns": own, "texts": texts}));
        }
    }
    Some(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of a text for each of `measures`, the last under a slicer of Toys that reaches it alone when `apart`.
    fn page_of(measures: &[&str], apart: bool) -> (Session, Vec<String>) {
        let mut s = Session::new();
        let rows = r#"#table({"Category", "Amount"}, {{"Bikes", 150}, {"Toys", 5}, {"Toys", 7}})"#;
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        run("model.new", json!({"name": "Shop"}));
        run(
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": rows}}),
        );
        for (name, ty) in [("Category", "string"), ("Amount", "double")] {
            run(
                "column.add",
                json!({"table": "Sales", "name": name, "data_type": ty}),
            );
        }
        for (name, dax, more) in [
            ("Total", "SUM(Sales[Amount])", json!({"format_string": "#,0.0"})),
            (
                "Lines",
                "COUNTROWS(Sales)",
                json!({"format_string_definition": "\"0 \\l\\i\\n\\e\\s\""}),
            ),
            ("Text", "\"of \" & [Lines]", json!({})),
            ("Blank", "BLANK()", json!({})),
            ("Wrong", "ERROR(\"no\")", json!({})),
        ] {
            let mut p = json!({"table": "Sales", "name": name, "expression": dax});
            p.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            run("measure.add", p);
        }
        run("report.new", json!({}));
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        let mut names = Vec::new();
        for (i, m) in measures.iter().enumerate() {
            let at = json!({"page": page, "visual_type": "textbox", "x": 20, "y": 20 + 60 * i, "width": 300, "height": 50, "fields": []});
            let v = run("visual.add", at)["visual"].as_str().unwrap().to_string();
            let words = json!([{"runs": [{"value": format!("[{m}]")}]}]);
            run(
                "textbox.set",
                json!({"page": page, "visual": v, "paragraphs": words}),
            );
            names.push(v);
        }
        if apart {
            let last = names.last().unwrap();
            run(
                "visual.filter",
                json!({"page": page, "visual": last, "field": "Sales[Category]", "in": ["Toys"]}),
            );
        }
        (s, names)
    }

    /// What each text says, and how many questions were asked one by one.
    fn said(s: &Session, names: &[String]) -> (Vec<Value>, u64) {
        let before = s.preview.turns();
        let snap = s.snapshot();
        let all = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        let of = |n: &String| {
            let v = all.iter().find(|v| v["name"] == **n).unwrap();
            json!([v["text"]["paragraphs"][0]["runs"][0], v["preview_reason"]])
        };
        let words = names.iter().map(of).collect();
        (words, s.preview.turns() - before)
    }

    #[test]
    fn texts_asked_together_say_what_each_says_alone() {
        let all = ["Total", "Lines", "Text", "Blank"];
        let without = |mut v: Value| {
            // (the name of its value in the file is drawn at random)
            v[0].as_object_mut().unwrap().remove("bound");
            v
        };
        let alone = |m: &str| {
            let (s, names) = page_of(&[m], false);
            without(said(&s, &names).0.remove(0))
        };
        let (s, names) = page_of(&all, false);
        let (words, asked) = said(&s, &names);
        assert_eq!(asked, 0, "asked one by one");
        for (m, w) in all.iter().zip(words) {
            assert_eq!(without(w), alone(m), "{m}");
        }
    }

    #[test]
    fn a_filter_of_its_own_or_an_error_is_no_one_elses() {
        // the text under its own filter is asked alone, the two others together
        let (s, names) = page_of(&["Total", "Lines", "Total"], true);
        let (words, asked) = said(&s, &names);
        assert_eq!(
            (words[0][0]["text"].clone(), asked),
            (json!("162.0"), 1),
            "{words:?}"
        );
        assert_eq!(words[2][0]["text"], "12.0");
        // a measure that fails says so in its own text, and the others say their value
        let (s, names) = page_of(&["Total", "Wrong", "Lines"], false);
        let (words, _) = said(&s, &names);
        assert_eq!(words[0][0]["text"], "162.0");
        assert!(words[1][1].is_string() && words[2][1].is_null(), "{words:?}");
    }
}
