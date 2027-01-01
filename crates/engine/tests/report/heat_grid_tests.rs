//! `visual.heat_grid` over a synthetic model: the matrix it writes, what its cells show, and the
//! order of the days.

use bicraft_engine::Session;
use bicraft_render::look::contrast;
use serde_json::{Value, json};

/// The least contrast of a figure with its cell (WCAG 2.1, 1.4.3).
const READS: f64 = 4.5;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// Visits(Day, DayNo?, Hour, N) with a row for each of `cells`, `[Total]` = SUM(N).
fn visits(cells: &[(&str, i64, Option<f64>)], numbered: bool) -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = cells
        .iter()
        .map(|(d, h, n)| {
            let no = DAYS.iter().position(|x| x == d).unwrap_or(0) + 1;
            let n = n.map_or("null".to_string(), |n| n.to_string());
            format!("{{\"{d}\", {no}, {h}, {n}}}")
        })
        .collect();
    let m = format!(
        "#table({{\"Day\", \"DayNo\", \"Hour\", \"N\"}}, {{{}}})",
        rows.join(", ")
    );
    run(&mut s, "model.new", json!({"name": "Visits"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Visits", "partition": {"source_type": "m", "expression": m}}),
    );
    for (c, ty) in [
        ("Day", "string"),
        ("DayNo", "int64"),
        ("Hour", "int64"),
        ("N", "double"),
    ] {
        if c != "DayNo" || numbered {
            run(
                &mut s,
                "column.add",
                json!({"table": "Visits", "name": c, "data_type": ty}),
            );
        }
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Visits", "name": "Total", "expression": "SUM(Visits[N])"}),
    );
    run(&mut s, "report.new", json!({}));
    s
}

/// A week of `hours` hours, every cell its own value from 1.
fn week(hours: i64, numbered: bool) -> Session {
    let cells: Vec<(&str, i64, Option<f64>)> = DAYS
        .iter()
        .zip(0i64..)
        .flat_map(|(d, i)| (0..hours).map(move |h| (*d, h, Some((i * hours + h + 1) as f64))))
        .collect();
    visits(&cells, numbered)
}

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

fn grid(s: &mut Session, more: Value) -> Value {
    let mut p =
        json!({"page": page(s), "rows": "Visits[Hour]", "columns": "Visits[Day]", "measure": "[Total]"});
    let o = p.as_object_mut().unwrap();
    o.extend(more.as_object().unwrap().clone());
    run(s, "visual.heat_grid", p)
}

/// The visual as the snapshot shows it.
fn shown(s: &Session, made: &Value) -> Value {
    s.snapshot()["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == made["visual"])
        .unwrap()
        .clone()
}

/// (row, column, value, fill, text colour) of every cell.
fn cells(s: &Session, made: &Value) -> Vec<(Value, Value, Value, Value, Value)> {
    let d = shown(s, made)["data"].clone();
    assert_eq!(d["status"], "ok", "{d}");
    let style = |r: usize, k: &str| {
        d["cell_styles"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["r"] == r && !c[k].is_null())
            .map_or(Value::Null, |c| c[k].clone())
    };
    d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, r)| {
            (
                r[0].clone(),
                r[1].clone(),
                r[2].clone(),
                style(i, "bg"),
                style(i, "fg"),
            )
        })
        .collect()
}

#[test]
fn a_grid_is_a_plain_matrix_coloured_by_its_cells() {
    let mut s = week(24, true);
    let r = grid(&mut s, json!({"title": "Visits"}));
    assert_eq!(
        (&r["scale"], &r["figures"]),
        (&json!("one"), &json!("shown")),
        "{r}"
    );
    assert_eq!(
        (&r["cells"]["rows"], &r["cells"]["columns"]),
        (&json!(24), &json!(7))
    );
    let v = shown(&s, &r);
    assert_eq!(
        (&v["type"], &v["title"]),
        (&json!("pivotTable"), &json!("Visits"))
    );
    let all = cells(&s, &r);
    assert_eq!(all.len(), 168);
    let fill = |x: f64| all.iter().find(|c| c.2 == x).unwrap().3.clone();
    // the ends of the scale are the least and the greatest cell, not a total
    assert_eq!(fill(1.0), r["colors"][0]);
    assert_eq!(fill(168.0), r["colors"][1]);
    for c in &all {
        let (bg, fg) = (c.3.as_str().unwrap(), c.4.as_str().unwrap());
        assert!(contrast(bg, fg) >= READS, "{c:?}");
    }
    // one step, taken back whole
    run(&mut s, "edit.undo", json!({}));
    assert!(s.report.as_ref().unwrap().pages[0].visuals.is_empty());
    assert!(
        s.model.as_ref().unwrap().tables[0].columns[0]
            .sort_by_column
            .is_none()
    );
}

#[test]
fn totals_are_not_coloured_nor_in_the_scale() {
    let mut s = week(3, true);
    let r = grid(&mut s, json!({"totals": true}));
    let all = cells(&s, &r);
    assert_eq!(all.iter().find(|c| c.2 == 21.0).unwrap().3, r["colors"][1]);
    let at = json!({"page": page(&s), "visual": r["visual"]});
    let props = run(&mut s, "visual.props", at);
    let props = props.get("props").unwrap_or(&props);
    for c in props["conditional"].as_array().unwrap() {
        // `values`, the default, is left out
        assert!(c["apply_to"].is_null() || c["apply_to"] == "values", "{c}");
    }
}

#[test]
fn a_blank_is_not_the_lowest_and_both_signs_give_two_directions() {
    let mut s = visits(
        &[
            ("Monday", 1, Some(-10.0)),
            ("Monday", 2, None),
            ("Tuesday", 1, Some(0.0)),
            ("Tuesday", 2, Some(30.0)),
        ],
        true,
    );
    let r = grid(&mut s, json!({}));
    assert_eq!(r["scale"], "two", "{r}");
    let why = r["scale_reason"].as_str().unwrap();
    assert!(why.contains("both signs"), "{why}");
    let all = cells(&s, &r);
    let of = |x: f64| all.iter().find(|c| c.2 == x).unwrap().3.clone();
    assert_eq!(
        [of(-10.0), of(0.0), of(30.0)].as_slice(),
        r["colors"].as_array().unwrap()
    );
    // a cell without a value is no row of the data: what is written keeps it uncoloured
    let at = json!({"page": page(&s), "visual": r["visual"]});
    let props = run(&mut s, "visual.props", at);
    let props = props.get("props").unwrap_or(&props);
    let rules = props["conditional"].as_array().unwrap();
    assert_eq!(rules.len(), 2, "{props}");
    for c in rules {
        assert_eq!(c.pointer("/rule/gradient/empty"), Some(&json!("none")), "{c}");
    }
    // asked otherwise
    let one = grid(&mut s, json!({"scale": "one"}));
    assert_eq!(one["colors"].as_array().unwrap().len(), 2);
}

#[test]
fn the_days_follow_the_week() {
    // by the number column of the table
    let mut s = week(2, true);
    let r = grid(&mut s, json!({}));
    assert_eq!(r["model_changes"][0]["sort_by_column"], "DayNo", "{r}");
    assert_eq!(r["model_changes"][0]["added"], json!([]));
    // by hidden columns of its own, from the day asked: a column cannot be sorted by one
    // calculated from it, so the grid shows a copy, under the column's name
    let mut s = week(2, false);
    let r = grid(&mut s, json!({"week_start": "sunday"}));
    let change = &r["model_changes"][0];
    assert_eq!(change["added"], json!(["Day order", "Day in order"]), "{r}");
    assert_eq!(r["columns"], "Visits[Day in order]");
    let v = shown(&s, &r);
    assert_eq!(v["fields"][1]["display_name"], "Day", "{}", v["fields"]);
    let mut days: Vec<Value> = cells(&s, &r).into_iter().map(|c| c.1).collect();
    days.dedup();
    assert_eq!(days.len(), 14, "{days:?}");
    assert_eq!(
        (&days[0], &days[6]),
        (&json!("Sunday"), &json!("Saturday")),
        "{days:?}"
    );
    let t = &s.model.as_ref().unwrap().tables[0];
    let of = |n: &str| t.columns.iter().find(|c| c.name == n).unwrap();
    assert!(of("Day order").is_hidden && of("Day in order").is_hidden);
    assert!(
        of("Day").sort_by_column.is_none(),
        "the author's column is left as it was"
    );
    // a second grid takes the same columns
    let before = s.model.clone();
    let again = grid(&mut s, json!({}));
    assert_eq!(again["model_changes"], json!([]));
    assert_eq!(again["columns"], "Visits[Day in order]");
    assert_eq!(before, s.model);
    // the model is left alone when asked
    let mut s = week(2, false);
    let before = s.model.clone();
    let r = grid(&mut s, json!({"order": "keep"}));
    assert_eq!(
        (&r["model_changes"], &r["columns"]),
        (&json!([]), &json!("Visits[Day]"))
    );
    assert_eq!(before, s.model);
}

#[test]
fn a_table_of_three_fields_becomes_a_grid_where_it_stands() {
    let mut s = week(3, true);
    let pg = page(&s);
    let fields = json!([{"role": "Values", "field": "Visits[Hour]"}, {"role": "Values", "field": "Visits[Day]"},
                        {"role": "Values", "field": "[Total]"}]);
    let t = run(
        &mut s,
        "visual.add",
        json!({"page": pg, "visual_type": "tableEx", "x": 40, "y": 60, "width": 500, "height": 300,
               "title": "Kept", "fields": fields}),
    );
    let r = run(
        &mut s,
        "visual.heat_grid",
        json!({"page": pg, "visual": t["visual"]}),
    );
    assert_eq!((&r["visual"], &r["rows"]), (&t["visual"], &json!("Visits[Hour]")));
    let v = shown(&s, &r);
    assert_eq!(
        (&v["type"], &v["title"], &v["x"]),
        (&json!("pivotTable"), &json!("Kept"), &json!(40.0))
    );
    assert_eq!(s.report.as_ref().unwrap().pages[0].visuals.len(), 1);
    // a visual of other fields is left as it was
    let c = run(
        &mut s,
        "visual.add",
        json!({"page": pg, "visual_type": "card", "x": 0, "y": 0, "width": 50, "height": 50,
               "fields": [{"role": "Values", "field": "[Total]"}]}),
    );
    let before = s.report.clone();
    let e = s
        .execute("visual.heat_grid", &json!({"page": pg, "visual": c["visual"]}))
        .unwrap_err();
    assert!(e.contains("two columns and one value"), "{e}");
    assert_eq!(before, s.report);
}

#[test]
fn colours_no_ink_reads_on_are_refused_with_figures_only() {
    let mut s = week(3, true);
    let (pg, ends) = (page(&s), json!({"low": "#FFFFFF", "high": "#000000"}));
    let mut p = json!({"page": pg, "rows": "Visits[Hour]", "columns": "Visits[Day]", "measure": "[Total]",
                       "figures": "shown"});
    p.as_object_mut()
        .unwrap()
        .extend(ends.as_object().unwrap().clone());
    let before = (s.report.clone(), s.model.clone());
    let e = s.execute("visual.heat_grid", &p).unwrap_err();
    assert!(e.contains("no ink reads"), "{e}");
    assert_eq!(before, (s.report.clone(), s.model.clone()));
    let r = grid(&mut s, ends);
    assert_eq!(r["figures"], "hidden", "{r}");
    // a hidden figure has the colour of its cell
    assert!(cells(&s, &r).iter().all(|c| !c.3.is_null() && c.3 == c.4));
}

/// Given another size, by any of the commands that give one, a heat grid has the sizes of its new room, those the
/// command run again gives; one whose column was set by hand keeps it.
#[test]
fn the_sizes_follow_a_grid_given_another_size() {
    let objects = |s: &Session, made: &Value| {
        let p = &s.report.as_ref().unwrap().pages[0];
        let v = p
            .visuals
            .iter()
            .find(|v| json!(v.name) == made["visual"])
            .unwrap();
        v.visual_extra["objects"].clone()
    };
    let mut s = week(6, true);
    let made = grid(&mut s, json!({"width": 640, "height": 360}));
    let (page, visual) = (made["page"].clone(), made["visual"].clone());
    let steps = |s: &mut Session| {
        run(s, "edit.history", json!({}))["undo"]
            .as_array()
            .unwrap()
            .len()
    };
    let before = (objects(&s, &made), steps(&mut s));
    let rect = json!({"visual": visual, "x": 0, "y": 0, "width": 420, "height": 560});
    run(&mut s, "visual.move", json!({"page": page, "visuals": [rect]}));
    let followed = objects(&s, &made);
    assert_ne!(followed, before.0);
    assert_eq!(steps(&mut s), before.1 + 1);
    run(
        &mut s,
        "visual.heat_grid",
        json!({"page": page, "visual": visual}),
    );
    assert_eq!(objects(&s, &made), followed, "what the command run again gives");
    // (the command run again, which changed nothing, may not be a step)
    while steps(&mut s) > before.1 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(objects(&s, &made), before.0);

    // moved only, or set by hand: as it was
    let at = json!({"page": page, "visual": visual, "x": 30});
    run(&mut s, "visual.set_position", at);
    assert_eq!(objects(&s, &made), before.0);
    run(
        &mut s,
        "visual.format",
        json!({"page": page, "visual": visual, "objects": [{"object": "grid", "property": "rowPadding", "value": 1}]}),
    );
    let own = objects(&s, &made);
    let wider = json!({"page": page, "visual": visual, "width": 800});
    run(&mut s, "visual.set_position", wider);
    assert_eq!(objects(&s, &made), own);
}
