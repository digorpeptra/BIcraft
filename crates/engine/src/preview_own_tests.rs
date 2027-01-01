//! A visual that reads a measure of its report shows what it would with the same measure in the model (`preview_own.rs`, G1399).

use serde_json::{Value, json};

use super::grid_tests::{add, run};
use super::said_tests::{asked, fields};
use crate::Session;

const PLUS: &str = "[Sold] + 1";

/// Sales by city and year, `[Sold]` in the model, and `[Plus]` in the report or in the model too.
fn sold(own: bool) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Sold"}));
    let rows = "DATATABLE(\"City\", STRING, \"Year\", INTEGER, \"Amount\", INTEGER, {{\"Oslo\", 2024, 10}, {\"Oslo\", 2025, 4}, \
                {\"Rome\", 2024, 3}, {\"Rome\", 2025, 8}, {\"Lima\", 2025, 9}})";
    let made = json!({"source_type": "calculated", "expression": rows});
    run(&mut s, "table.add", json!({"name": "T", "partition": made}));
    let of = json!({"table": "T", "name": "Sold", "expression": "SUM(T[Amount])"});
    run(&mut s, "measure.add", of);
    run(&mut s, "report.new", json!({}));
    let first = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "page.rename",
        json!({"page": first, "display_name": "Main"}),
    );
    let of = json!({"table": "T", "name": "Plus", "expression": PLUS, "format_string": "0.00"});
    run(&mut s, if own { "report_measure.add" } else { "measure.add" }, of);
    // (one that reads the other)
    let of = json!({"table": "T", "name": "Twice", "expression": "[Plus] * 2"});
    run(&mut s, if own { "report_measure.add" } else { "measure.add" }, of);
    s
}

fn visual<'a>(s: &'a mut Session, v: &str) -> &'a mut bicraft_report::Visual {
    let visuals = &mut s.report.as_mut().unwrap().pages[0].visuals;
    visuals.iter_mut().find(|x| x.name == v).unwrap()
}

/// What is said of `[Sold]` in `of`, a filter or a sort, said of `measure` (the commands take those of the model alone: a file
/// has them of the report too, with the report as their source).
fn by(of: &Value, measure: &str, own: bool) -> Value {
    fn walk(v: &mut Value, measure: &str, own: bool) -> bool {
        match v {
            Value::Object(o) if o.get("Property") == Some(&json!("Sold")) => {
                o.insert("Property".into(), json!(measure));
                let source = o["Expression"]["SourceRef"].as_object_mut();
                if own && let Some(source) = source.filter(|s| s.contains_key("Entity")) {
                    source.insert("Schema".into(), json!("extension"));
                }
                true
            }
            Value::Object(o) => o.values_mut().fold(false, |on, x| walk(x, measure, own) | on),
            Value::Array(l) => l.iter_mut().fold(false, |on, x| walk(x, measure, own) | on),
            _ => false,
        }
    }
    let mut out = of.clone();
    assert!(walk(&mut out, measure, own), "{of}");
    out
}

/// The data of each visual that reads `[Plus]` or `[Twice]`, in one way or another.
fn shown(s: &mut Session, own: bool) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    let mut of = |s: &mut Session, what: &str, v: &str| {
        let mut d = asked(s, v);
        // (the format of a measure of the model is with the model)
        for c in d["columns"].as_array_mut().into_iter().flatten() {
            c.as_object_mut().unwrap().remove("format_string");
        }
        out.push((what.to_string(), d));
    };
    for (kind, by) in [
        (
            "tableEx",
            vec![("Values", "T[City]"), ("Values", "[Sold]"), ("Values", "[Plus]")],
        ),
        ("card", vec![("Values", "[Twice]")]),
        (
            "clusteredColumnChart",
            vec![("Category", "T[City]"), ("Y", "[Plus]"), ("Y", "[Twice]")],
        ),
        (
            "pivotTable",
            vec![("Rows", "T[City]"), ("Columns", "T[Year]"), ("Values", "[Plus]")],
        ),
    ] {
        let v = add(s, "Main", kind, fields(&by));
        of(s, kind, &v);
    }
    let table = [("Values", "T[City]"), ("Values", "[Sold]")];
    for (what, filter) in [
        (
            "filtered by Plus",
            json!({"field": "[Sold]", "op": ">", "value": 11}),
        ),
        (
            "the first by Twice",
            json!({"field": "T[City]", "top": 1, "by": "[Sold]"}),
        ),
    ] {
        let v = add(s, "Main", "tableEx", fields(&table));
        let mut p = filter;
        (p["page"], p["visual"]) = (json!("Main"), json!(v));
        run(s, "visual.filter", p);
        let measure = what.rsplit(' ').next().unwrap();
        let filters = &mut visual(s, &v).filter_config;
        *filters = serde_json::from_value(by(&json!(filters), measure, own)).unwrap();
        of(s, what, &v);
    }
    let v = add(
        s,
        "Main",
        "tableEx",
        fields(&[("Values", "T[City]"), ("Values", "[Plus]"), ("Values", "[Sold]")]),
    );
    let sort = json!({"page": "Main", "visual": v, "field": "[Sold]", "direction": "asc"});
    run(s, "visual.set_sort", sort);
    let sort = &mut visual(s, &v).visual_extra["query"]["sortDefinition"];
    *sort = by(sort, "Plus", own);
    of(s, "sorted", &v);
    out
}

#[test]
fn a_visual_reads_a_measure_of_its_report_as_one_of_the_model() {
    let (own, model) = (shown(&mut sold(true), true), shown(&mut sold(false), false));
    for ((what, a), (_, b)) in own.iter().zip(&model) {
        assert_eq!(a["status"], "ok", "{what}: {a}");
        assert_eq!(a, b, "{what}");
    }
    let rows = |what: &str| own.iter().find(|(w, _)| w == what).unwrap().1["rows"].clone();
    assert_eq!(rows("card"), json!([[70]]));
    assert_eq!(rows("filtered by Plus").as_array().unwrap().len(), 2);
    assert_eq!(rows("the first by Twice"), json!([["Oslo", 14]]));
    assert_eq!(
        rows("sorted"),
        json!([["Lima", 10, 9], ["Rome", 12, 11], ["Oslo", 15, 14]])
    );
}

/// Its edit is one of what the visual shows, which is not kept from before; and its export is written, with its format.
#[test]
fn an_edit_of_a_measure_of_the_report_shows() {
    let mut s = sold(true);
    let v = add(&mut s, "Main", "card", fields(&[("Values", "[Plus]")]));
    let shown = |s: &Session| {
        let snap = s.snapshot();
        let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap().iter();
        visuals
            .filter(|x| x["name"] == v.as_str())
            .map(|x| x["data"].clone())
            .next()
            .unwrap()
    };
    let d = shown(&s);
    assert_eq!(
        (&d["rows"][0][0], &d["columns"][0]["format_string"]),
        (&json!(35), &json!("0.00")),
        "{d}"
    );
    run(
        &mut s,
        "report_measure.set",
        json!({"name": "Plus", "expression": "[Sold] + 100"}),
    );
    assert_eq!(shown(&s)["rows"][0][0], 134);
    let out = crate::tempdir::TempPath::new("own-measure", "plus.csv");
    let p = json!({"visual": v, "out": out.display().to_string()});
    run(&mut s, "visual.export_data", p);
    let text = std::fs::read_to_string(&*out).unwrap();
    assert!(text.contains("Plus") && text.contains("134.00"), "{text}");
}
