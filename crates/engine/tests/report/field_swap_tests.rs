//! A visual taken from one report into another, with the fields of that other model
//! (`visual.paste {fields}`, `visual.replace_fields`, docs/inspiration.md "Take a visual").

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

/// A level of a hierarchy the other model does not have is said and replaced, and the formatting that
/// names it follows; a visual calculation follows the new name of the value it computes with.
#[test]
fn a_level_is_replaced_and_a_calculation_follows_the_new_names() {
    let mut a = source();
    run(
        &mut a,
        "hierarchy.add",
        json!({"table": "Sales", "name": "Range", "levels": ["Family", "Month"]}),
    );
    let v = add(
        &mut a,
        "tableEx",
        json!([{"role": "Values", "field": "[Revenue]"}]),
    );
    let p = page(&a);
    run(
        &mut a,
        "visual.bind_hierarchy",
        json!({"page": p, "visual": v, "role": "Values", "table": "Sales", "hierarchy": "Range", "levels": ["Family"]}),
    );
    run(
        &mut a,
        "visual.calculation.add",
        json!({"page": p, "visual": v, "name": "Double", "expression": "[Revenue] * 2 // [Revenue]"}),
    );
    run(
        &mut a,
        "visual.format",
        json!({"page": p, "visual": v, "objects": [{"object": "columnWidth", "property": "value", "value": 222.0,
               "selector": {"metadata": "Sales.Range.Family"}}]}),
    );
    let clip = copy(&mut a, &v);

    let mut b = target();
    let pb = page(&b);
    let out = run(&mut b, "visual.paste", json!({"page": pb, "clip": clip}));
    let missing: Vec<&str> = out["missing"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["field"].as_str().unwrap())
        .collect();
    assert_eq!(missing, ["[Revenue]", "'Sales'[Range].[Family]"], "{out}");
    run(&mut b, "edit.undo", json!({}));

    let out = run(
        &mut b,
        "visual.paste",
        json!({"page": pb, "clip": clip, "fields": [{"from": "Sales[Range].[Family]", "to": "Visits[Town]"},
               {"from": "[Revenue]", "to": "[Visitors]"}]}),
    );
    assert_eq!(out["missing"], json!([]), "{out}");
    assert_eq!(run(&mut b, "report.validate", json!({}))["valid"], true);
    let text = serde_json::to_string(only(&b)).unwrap();
    assert!(!text.contains("Range") && !text.contains("\\u0001"), "{text}");
    assert!(
        only(&b).visual_extra["objects"]
            .to_string()
            .contains("Visits.Town"),
        "the width of the column came too: {text}"
    );
    assert!(
        text.contains("[Visitors] * 2 // [Revenue]"),
        "the calculation names the new measure, its comment left: {text}"
    );
    assert!(drawn(&mut b).iter().any(|t| t == "36"), "{:?}", drawn(&mut b));

    // a calculation is taken out by its name, and what computed with a field taken out is said
    let v = only(&b).name.clone();
    let out = run(
        &mut b,
        "visual.replace_fields",
        json!({"page": pb, "visual": v, "fields": [{"from": "[Visitors]", "to": null}]}),
    );
    assert_eq!(out["replaced"][0]["calculations"], json!(["Double"]), "{out}");
    run(
        &mut b,
        "visual.replace_fields",
        json!({"page": pb, "visual": v, "fields": [{"from": "[Double]", "to": null}]}),
    );
    assert_eq!(only(&b).fields.len(), 1);
}

/// A column becomes a level of this model's hierarchy, and a group another column.
#[test]
fn a_column_becomes_a_level_and_a_group_a_column() {
    let mut s = target();
    run(
        &mut s,
        "hierarchy.add",
        json!({"table": "Visits", "name": "Place", "levels": ["Town", "Day"]}),
    );
    let v = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Visits[Day]"}, {"role": "Y", "field": "[Visitors]"}]),
    );
    let p = page(&s);
    let all = |to: &str, from: &str| json!({"page": p, "visual": v, "fields": [{"from": from, "to": to}]});
    run(
        &mut s,
        "visual.replace_fields",
        all("Visits[Place].[Town]", "Visits[Day]"),
    );
    assert_eq!(run(&mut s, "report.validate", json!({}))["valid"], true);
    assert!(drawn(&mut s).iter().any(|t| t.contains("Turin")));
    let e = fails(&mut s, all("Visits[Place].[Town]", "[Visitors]"));
    assert!(e.contains("is a value"), "{e}");

    run(
        &mut s,
        "column.group",
        json!({"table": "Visits", "column": "Town", "name": "Country", "groups": [{"name": "Norway", "values": ["Oslo"]}]}),
    );
    run(
        &mut s,
        "visual.replace_fields",
        all("Visits[Country]", "Visits[Place].[Town]"),
    );
    // as Desktop writes a group
    let held = bicraft_report::query::group_ref_json("Visits", "Country", &[("Visits", "Town")]);
    let x = &mut s.report.as_mut().unwrap().pages[0].visuals[0];
    x.fields[0].field = bicraft_report::FieldRef::Other { raw: held };
    x.visual_extra.shift_remove("query");
    let e = fails(&mut s, all("[Visitors]", "Visits[Country]"));
    assert!(e.contains("groups"), "{e}");
    run(
        &mut s,
        "visual.replace_fields",
        all("Visits[Town]", "Visits[Country]"),
    );
    assert!(!serde_json::to_string(only(&s)).unwrap().contains("Group"));
    assert!(drawn(&mut s).iter().any(|t| t.contains("Turin")));
}

/// A measure comes along with its formula, the measure that one is made of and its format, written with
/// the columns chosen here; nothing is made when a column it names has no answer.
#[test]
fn a_measure_comes_along_with_its_formula() {
    let mut a = source();
    run(
        &mut a,
        "measure.add",
        json!({"table": "Sales", "name": "Mean", "format_string": "0.0",
               "expression": "DIVIDE([Revenue], COUNTROWS(Sales)) + 0 * SUMX(Sales, Sales[Amount])"}),
    );
    let v = add(
        &mut a,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Family]"}, {"role": "Y", "field": "[Mean]"}]),
    );
    let clip = copy(&mut a, &v);

    let mut b = target();
    let pb = page(&b);
    let out = run(&mut b, "visual.paste", json!({"page": pb, "clip": clip}));
    let mean = &out["missing"][1];
    assert_eq!(
        (mean["definition"].clone(), mean["needs"][0]["field"].clone()),
        (json!(true), json!("Sales[Amount]")),
        "{out}"
    );
    run(&mut b, "edit.undo", json!({}));

    let (model, report) = (b.model.clone(), b.report.clone());
    let paste = |fields: Value| json!({"page": pb, "clip": clip, "bring": true, "fields": fields});
    let family = json!({"from": "Sales[Family]", "to": "Visits[Town]"});
    let e = b
        .execute("visual.paste", &paste(json!([family])))
        .unwrap_err()
        .to_string();
    assert!(e.contains("Sales[Amount]"), "{e}");
    assert!(b.model == model && b.report == report);

    let out = run(
        &mut b,
        "visual.paste",
        paste(json!([family, {"from": "Sales[Amount]", "to": "Visits[People]"}])),
    );
    assert_eq!(out["missing"], json!([]), "{out}");
    let made = |b: &Session, n: &str| {
        let (t, m) = b.model.as_ref().unwrap().measure(n).unwrap();
        (t.name.clone(), m.expression.clone(), m.format_string.clone())
    };
    assert_eq!(
        made(&b, "Mean"),
        (
            "Visits".into(),
            "DIVIDE([Revenue], COUNTROWS(Visits)) + 0 * SUMX(Visits, Visits[People])".into(),
            Some("0.0".into())
        )
    );
    assert_eq!(made(&b, "Revenue").1, "SUM(Visits[People])");
    assert_eq!(run(&mut b, "report.validate", json!({}))["valid"], true);
    // Oslo: (7 + 11) / 2
    assert!(
        drawn(&mut b).iter().any(|t| t.contains("Oslo")),
        "{:?}",
        drawn(&mut b)
    );
    let mean = run(
        &mut b,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"x\", CALCULATE([Mean], Visits[Town] = \"Oslo\"))"}),
    );
    assert_eq!(mean["results"][0]["rows"][0]["[x]"], json!(9.0), "{mean}");
    // one step, model and report together
    run(&mut b, "edit.undo", json!({}));
    assert!(b.model == model && b.report == report);
}

/// The fields chosen after a paste are undone with it; the same choice made later is a step of its own.
#[test]
fn a_paste_and_the_choice_of_its_fields_are_one_step() {
    let mut a = source();
    let v = add(
        &mut a,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Family]"}, {"role": "Y", "field": "[Revenue]"}]),
    );
    let clip = copy(&mut a, &v);
    let mut b = target();
    let pb = page(&b);
    let steps = |b: &mut Session| {
        run(b, "edit.history", json!({}))["undo"]
            .as_array()
            .unwrap()
            .len()
    };
    let before = steps(&mut b);
    let out = run(&mut b, "visual.paste", json!({"page": pb, "clip": clip}));
    let chosen = json!({"page": pb, "visuals": out["visuals"], "with_paste": true, "bring": true,
        "definitions": out["definitions"],
        "fields": [{"from": "Sales[Family]", "to": "Visits[Town]"}, {"from": "Sales[Amount]", "to": "Visits[People]"}]});
    let out = run(&mut b, "visual.replace_fields", chosen);
    assert_eq!(out["missing"], json!([]), "{out}");
    assert_eq!(steps(&mut b), before + 1);
    run(&mut b, "edit.undo", json!({}));
    assert!(b.report.as_ref().unwrap().pages[0].visuals.is_empty());
    assert!(b.model.as_ref().unwrap().measure("Revenue").is_none());
    run(&mut b, "edit.redo", json!({}));
    assert!(drawn(&mut b).iter().any(|t| t.contains("Turin")));

    // after another edit, nothing is joined
    let v = only(&b).name.clone();
    run(
        &mut b,
        "visual.set_title",
        json!({"page": pb, "visual": v, "title": "Here"}),
    );
    run(
        &mut b,
        "visual.replace_fields",
        json!({"page": pb, "visual": v, "with_paste": true, "fields": [{"from": "Visits[Town]", "to": "Visits[Day]"}]}),
    );
    run(&mut b, "edit.undo", json!({}));
    let text = serde_json::to_string(only(&b)).unwrap();
    assert!(text.contains("Here") && text.contains("Town"), "{text}");
}

/// The bookmarks keep the sort with the new field, and nothing of the old one's values; what a slicer has
/// selected of the old field goes, and the values that colours name are said.
#[test]
fn bookmarks_follow_and_old_values_are_said() {
    let mut s = source();
    let v = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Family]"}, {"role": "Y", "field": "[Revenue]"}]),
    );
    let p = page(&s);
    run(
        &mut s,
        "visual.series",
        json!({"page": p, "visual": v, "target": {"field": "Sales[Family]", "value": "Bikes"}, "color": "#AA3300"}),
    );
    run(
        &mut s,
        "visual.filter",
        json!({"page": p, "visual": v, "field": "Sales[Family]", "in": ["Bikes"]}),
    );
    run(
        &mut s,
        "view.interact",
        json!({"page": p, "visual": v, "action": "sort", "field": "Sales[Family]", "direction": "desc"}),
    );
    run(&mut s, "bookmark.capture", json!({"display_name": "Mine"}));
    let held = |s: &Session| s.report.as_ref().unwrap().bookmarks[0].document.to_string();
    assert!(
        held(&s).contains("Family") && held(&s).contains("Bikes"),
        "{}",
        held(&s)
    );
    let out = run(
        &mut s,
        "visual.replace_fields",
        json!({"page": p, "visual": v, "fields": [{"from": "Sales[Family]", "to": "Sales[Month]"}]}),
    );
    assert_eq!(out["replaced"][0]["values"], json!(["Bikes"]), "{out}");
    assert_eq!(out["bookmarks"], 1, "{out}");
    assert!(
        !held(&s).contains("Family") && !held(&s).contains("Bikes") && held(&s).contains("Month"),
        "{}",
        held(&s)
    );
    run(&mut s, "bookmark.apply", json!({"bookmark": "Mine"}));
    assert_eq!(run(&mut s, "report.validate", json!({}))["valid"], true);

    run(&mut s, "visual.remove", json!({"page": p, "visual": v}));
    let v = add(
        &mut s,
        "slicer",
        json!([{"role": "Values", "field": "Sales[Family]"}]),
    );
    run(
        &mut s,
        "view.interact",
        json!({"page": p, "visual": v, "action": "slicer_set", "values": ["Bikes"]}),
    );
    run(&mut s, "bookmark.capture", json!({"display_name": "Chosen"}));
    run(&mut s, "bookmark.apply", json!({"bookmark": "Chosen"}));
    let held = serde_json::to_string(only(&s)).unwrap();
    assert!(held.contains("Bikes"), "{held}");
    let out = run(
        &mut s,
        "visual.replace_fields",
        json!({"page": p, "visual": v, "fields": [{"from": "Sales[Family]", "to": "Sales[Month]"}]}),
    );
    assert_eq!(
        out["replaced"][0]["filters_removed"], 2,
        "the slicer's and the bookmark's: {out}"
    );
    assert!(
        !serde_json::to_string(s.report.as_ref().unwrap())
            .unwrap()
            .contains("Bikes")
    );
}
