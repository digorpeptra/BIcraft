//! A visual taken from one report into another, with the fields of that other model
//! (`visual.paste {fields}`, `visual.replace_fields`, docs/dev/templates.md "Take a visual").

use serde_json::{Value, json};

use bicraft_engine::Session;
use bicraft_report::Visual;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn fails(s: &mut Session, params: Value) -> String {
    let before = s.report.clone();
    let e = s
        .execute("visual.replace_fields", &params)
        .expect_err("it should be refused");
    assert!(s.report == before, "a refusal changes nothing");
    e.to_string()
}

/// The report the visual comes from: sales by family and month.
fn source() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "From"})),
        (
            "table.enter_data",
            json!({"name": "Sales", "columns": [{"name": "Family", "type": "text"}, {"name": "Month", "type": "date"}, {"name": "Amount", "type": "number"}],
                   "rows": [["Bikes", "2026-01-01", 10], ["Helmets", "2026-01-01", 20], ["Bikes", "2026-02-01", 30], ["Helmets", "2026-02-01", 5]]}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Revenue", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
    ] {
        run(&mut s, id, p);
    }
    s
}

/// The report it goes to: visits by town and day, other names throughout.
fn target() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "To"})),
        (
            "table.enter_data",
            json!({"name": "Visits", "columns": [{"name": "Town", "type": "text"}, {"name": "Day", "type": "date"}, {"name": "People", "type": "whole"}],
                   "rows": [["Oslo", "2026-03-01", 7], ["Turin", "2026-03-01", 9], ["Oslo", "2026-03-02", 11], ["Turin", "2026-03-02", 2]]}),
        ),
        (
            "measure.add",
            json!({"table": "Visits", "name": "Visitors", "expression": "SUM(Visits[People])"}),
        ),
        ("report.new", json!({})),
    ] {
        run(&mut s, id, p);
    }
    s
}

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

fn only(s: &Session) -> &Visual {
    let v = &s.report.as_ref().unwrap().pages[0].visuals;
    assert_eq!(v.len(), 1);
    &v[0]
}

fn add(s: &mut Session, ty: &str, fields: Value) -> String {
    let p = page(s);
    let v = run(
        s,
        "visual.add",
        json!({"page": p, "visual_type": ty, "x": 0, "y": 0, "width": 600, "height": 360, "fields": fields}),
    );
    v["visual"].as_str().unwrap().to_string()
}

fn copy(s: &mut Session, v: &str) -> Value {
    let p = page(s);
    run(s, "visual.copy", json!({"page": p, "visual": v}))["clip"].clone()
}

/// The texts drawn on the first page.
fn drawn(s: &mut Session) -> Vec<String> {
    let tmp = crate::tempdir::TempDir::new("field-swap");
    let png = tmp.path().join("p.png");
    let r = run(
        s,
        "report.render",
        json!({"page": 0, "out": png, "system_fonts": false, "badges": false, "text_dump": true}),
    );
    let dump: Value = serde_json::from_slice(&std::fs::read(png.with_extension("json")).unwrap()).unwrap();
    r["pages"][0]["texts"]
        .as_array()
        .or_else(|| dump["texts"].as_array())
        .unwrap()
        .iter()
        .map(|t| t["t"].as_str().unwrap().to_string())
        .collect()
}

/// One of BIcraft's visuals copied into a report that never had it, whose model has no field of
/// that name: the answer says which fields to choose, and with them chosen it draws there, its
/// formatting kept, and the same once saved and opened again.
#[test]
fn a_visual_copied_into_another_report_draws_with_the_fields_chosen_there() {
    let mut a = source();
    let v = add(
        &mut a,
        "bicraftLineAreaPlus",
        json!([{"role": "axis", "field": "Sales[Month]"}, {"role": "series", "field": "Sales[Family]"}, {"role": "value", "field": "[Revenue]"}]),
    );
    let pa = page(&a);
    run(
        &mut a,
        "visual.format",
        json!({"page": pa, "visual": v, "objects": [{"object": "lines", "property": "story", "value": true}]}),
    );
    let clip = copy(&mut a, &v);

    let mut b = target();
    let pb = page(&b);
    // as it comes: what to choose is said, with what each field was
    let out = run(&mut b, "visual.paste", json!({"page": pb, "clip": clip}));
    let missing: Vec<(&str, &str)> = out["missing"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["field"].as_str().unwrap(),
                m["type"].as_str().unwrap_or("measure"),
            )
        })
        .collect();
    assert_eq!(
        missing,
        [
            ("Sales[Month]", "date"),
            ("Sales[Family]", "text"),
            ("[Revenue]", "measure")
        ]
    );
    assert_eq!(out["installed"], json!(["bicraftLineAreaPlus"]), "{out}");
    run(&mut b, "edit.undo", json!({}));
    assert!(b.report.as_ref().unwrap().pages[0].visuals.is_empty());

    let fields = json!([{"from": "Sales[Month]", "to": "Visits[Day]"}, {"from": "Sales[Family]", "to": "Visits[Town]"},
                        {"from": "[Revenue]", "to": "[Visitors]"}]);
    let out = run(
        &mut b,
        "visual.paste",
        json!({"page": pb, "clip": clip, "fields": fields}),
    );
    assert_eq!(out["missing"], json!([]), "{out}");
    assert_eq!(out["warnings"], json!([]), "{out}");
    let checked = run(&mut b, "report.validate", json!({}));
    assert_eq!(checked["valid"], true, "{checked}");
    let texts = drawn(&mut b);
    assert!(texts.iter().any(|t| t.contains("Turin")), "{texts:?}");
    let look = only(&b).visual_extra["objects"].clone();
    assert!(look.to_string().contains("story"), "the look came too: {look}");

    let tmp = crate::tempdir::TempDir::new("field-swap-save");
    for name in ["To.pbip", "To.pbix"] {
        let path = tmp.path().join(name);
        run(&mut b, "file.save_as", json!({"path": path}));
        let mut again = Session::new();
        run(&mut again, "file.open", json!({"path": path}));
        assert_eq!(only(&again).fields, only(&b).fields, "{name}");
        assert_eq!(drawn(&mut again), texts, "{name}");
    }
}

/// A value may be another kind of value: a measure becomes a column added up, or counted when it
/// holds text, and the sort and the series formatting that name it follow.
#[test]
fn a_replaced_value_keeps_its_sort_and_its_colour() {
    let mut s = target();
    run(
        &mut s,
        "measure.add",
        json!({"table": "Visits", "name": "Days", "expression": "COUNTROWS(Visits)"}),
    );
    let v = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Visits[Town]"}, {"role": "Y", "field": "[Visitors]"}, {"role": "Y", "field": "[Days]"}]),
    );
    let p = page(&s);
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": p, "visual": v, "field": "[Visitors]", "direction": "ascending"}),
    );
    run(
        &mut s,
        "visual.series",
        json!({"page": p, "visual": v, "target": "[Visitors]", "color": "#AA3300"}),
    );
    run(
        &mut s,
        "visual.replace_fields",
        json!({"page": p, "visual": v, "fields": [{"from": "[Visitors]", "to": "Visits[People]"}]}),
    );
    let text = serde_json::to_string(only(&s)).unwrap();
    assert!(!text.contains("Visitors"), "{text}");
    let extra = &only(&s).visual_extra;
    assert!(
        extra["query"]["sortDefinition"].to_string().contains("People"),
        "{text}"
    );
    assert!(
        extra["objects"].to_string().contains("Sum(Visits.People)"),
        "{text}"
    );
    // back to a measure, from an aggregated column
    run(
        &mut s,
        "visual.replace_fields",
        json!({"page": p, "visual": v, "fields": [{"from": "Visits[People]", "to": "[Visitors]"}]}),
    );
    let text = serde_json::to_string(only(&s)).unwrap();
    assert!(!text.contains("People"), "{text}");
    // a text column alone is counted
    let out = run(
        &mut s,
        "visual.replace_fields",
        json!({"page": p, "visual": v, "fields": [{"from": "[Visitors]", "to": "Visits[Town]"}]}),
    );
    assert!(
        out["replaced"][0]["to"].as_str().unwrap().starts_with("Count"),
        "{out}"
    );
    // the town that groups the columns did not become a count
    assert!(only(&s).fields.iter().any(|b| b.role == "Category"
        && matches!(&b.field, bicraft_report::FieldRef::Column { column, .. } if column == "Town")));
}

/// Two fields exchanged do not end up as one; a field taken out leaves its role; the filter on a
/// replaced column goes, since it lists the old column's values; a grouping column is not
/// replaced by a measure.
#[test]
fn fields_are_exchanged_taken_out_and_refused() {
    let mut s = source();
    let v = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Month]"}, {"role": "Series", "field": "Sales[Family]"}, {"role": "Y", "field": "[Revenue]"}]),
    );
    let p = page(&s);
    run(
        &mut s,
        "visual.filter",
        json!({"page": p, "visual": v, "field": "Sales[Family]", "in": ["Bikes"]}),
    );
    let field = |s: &Session, role: &str| -> Option<String> {
        only(s)
            .fields
            .iter()
            .find(|b| b.role == role)
            .map(|b| match &b.field {
                bicraft_report::FieldRef::Column { column, .. } => column.clone(),
                other => panic!("{other:?}"),
            })
    };
    let out = run(
        &mut s,
        "visual.replace_fields",
        json!({"page": p, "visual": v, "fields": [{"from": "Sales[Month]", "to": "Sales[Family]"}, {"from": "Sales[Family]", "to": "Sales[Month]"}]}),
    );
    assert_eq!(field(&s, "Category").as_deref(), Some("Family"));
    assert_eq!(field(&s, "Series").as_deref(), Some("Month"));
    assert_eq!(out["replaced"][1]["filters_removed"], 1, "{out}");
    assert!(only(&s).filter_config.is_none());

    let e = fails(
        &mut s,
        json!({"page": p, "visual": v, "fields": [{"from": "Sales[Family]", "to": "[Revenue]"}]}),
    );
    assert!(e.contains("groups"), "{e}");
    let e = fails(
        &mut s,
        json!({"page": p, "visual": v, "fields": [{"from": "Sales[Amount]", "to": "[Revenue]"}]}),
    );
    assert!(e.contains("do not show"), "{e}");

    run(
        &mut s,
        "visual.replace_fields",
        json!({"page": p, "visual": v, "fields": [{"from": "Sales[Month]", "to": null}]}),
    );
    assert_eq!(field(&s, "Series"), None);
    assert!(!serde_json::to_string(only(&s)).unwrap().contains("Month"));
}
