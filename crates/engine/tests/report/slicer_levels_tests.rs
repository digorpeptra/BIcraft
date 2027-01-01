//! A slicer of several fields (G29): its items opened, its members chosen at any level, and the figures of the
//! page under each choice.

use bicraft_engine::Session;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Sales(Year, Month, Shop, Amount), many-to-one Shops(Shop, Town): each amount is a power of 2, so a total
/// says which rows it has. A slicer `s` of `fields`, a card `c` of the total.
fn session(fields: &[&str]) -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Year", "Month", "Shop", "Amount"}, {{2024, "Jan", "A", 1}, {2024, "Feb", "A", 2}, {2024, "Mar", "B", 4}, {2025, "Jan", "B", 8}, {2025, "Feb", "A", 16}, {2025, "Mar", "B", 32}})"#;
    let shops = r#"#table({"Shop", "Town"}, {{"A", "Lille"}, {"B", "Nice"}})"#;
    let table = |name: &str, m: &str| {
        (
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": m}}),
        )
    };
    let column = |table: &str, name: &str, ty: &str| {
        (
            "column.add",
            json!({"table": table, "name": name, "data_type": ty}),
        )
    };
    let fields: Vec<Value> = fields
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let visual = |ty: &str, x: i32, fields: Value| {
        (
            "visual.add",
            json!({"page": "Main", "visual_type": ty, "x": x, "y": 0, "width": 200, "height": 300,
                              "fields": fields}),
        )
    };
    let steps = [
        ("model.new", json!({"name": "Shop"})),
        table("Sales", sales),
        table("Shops", shops),
        column("Sales", "Year", "int64"),
        column("Sales", "Month", "string"),
        column("Sales", "Shop", "string"),
        column("Sales", "Amount", "int64"),
        column("Shops", "Shop", "string"),
        column("Shops", "Town", "string"),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Shop]", "to": "Shops[Shop]"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
        visual("slicer", 0, Value::from(fields)),
        visual("card", 300, json!([{"role": "Values", "field": "[Total]"}])),
    ];
    for (id, p) in steps {
        run(&mut s, id, p);
    }
    let page = s
        .report
        .as_mut()
        .and_then(|r| r.pages.iter_mut().find(|p| p.display_name == "Main"));
    for (v, name) in page.unwrap().visuals.iter_mut().zip(["s", "c"]) {
        v.name = name.into();
    }
    s
}

fn visual(s: &Session, name: &str) -> Value {
    let snap = s.snapshot();
    let pages = snap["report"]["pages"].as_array().unwrap().iter();
    let mut all = pages.flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default());
    all.find(|v| v["name"] == name).unwrap()
}

/// The card's total (`null`: no row).
fn total(s: &Session) -> Value {
    let v = visual(s, "c");
    assert_eq!(v["data"]["status"], "ok", "{v}");
    v["data"]["rows"][0][0].clone()
}

fn act(s: &mut Session, mut p: Value) -> Value {
    p["page"] = json!("Main");
    p["visual"] = json!("s");
    run(s, "view.interact", p)
}

fn toggle(s: &mut Session, path: Value) {
    act(s, json!({"action": "slicer_toggle", "path": path, "ctrl": true}));
}

const YEAR_MONTH: [&str; 2] = ["Sales[Year]", "Sales[Month]"];

#[test]
fn a_member_of_any_level_filters_the_page() {
    let mut s = session(&YEAR_MONTH);
    assert_eq!(total(&s), json!(63));
    // a month of one year, not that month of the other
    act(&mut s, json!({"action": "slicer_toggle", "path": [2025, "Jan"]}));
    assert_eq!(total(&s), json!(8));
    assert_eq!(visual(&s, "s")["slicer"]["paths"], json!([[2025, "Jan"]]));
    // with Ctrl, a whole year beside it
    toggle(&mut s, json!([2024]));
    assert_eq!(total(&s), json!(8 + 7));
    // a month left out of that year, then taken back
    toggle(&mut s, json!([2024, "Feb"]));
    assert_eq!(total(&s), json!(8 + 5));
    toggle(&mut s, json!([2024, "Feb"]));
    assert_eq!(total(&s), json!(8 + 7));
    // a year ticked in part is ticked whole
    toggle(&mut s, json!([2025]));
    assert_eq!(total(&s), json!(63));
    // a plain click is that item alone, and a second one nothing
    act(&mut s, json!({"action": "slicer_toggle", "value": 2024}));
    assert_eq!(total(&s), json!(7));
    act(&mut s, json!({"action": "slicer_toggle", "value": 2024}));
    assert_eq!(total(&s), json!(63));
    // everything but a year, one of its months back
    act(
        &mut s,
        json!({"action": "slicer_set", "values": [[2024], [2024, "Mar"]], "inverted": true}),
    );
    assert_eq!(total(&s), json!(56 + 4));
    let sl = visual(&s, "s")["slicer"].clone();
    assert_eq!(
        (&sl["paths"], &sl["inverted"]),
        (&json!([[2024], [2024, "Mar"]]), &json!(true))
    );
}

#[test]
fn the_levels_may_be_of_two_tables_and_more_than_two() {
    let mut s = session(&["Shops[Town]", "Sales[Year]", "Sales[Month]"]);
    toggle(&mut s, json!(["Lille", 2024]));
    assert_eq!(total(&s), json!(3));
    toggle(&mut s, json!(["Lille", 2024, "Jan"]));
    assert_eq!(total(&s), json!(2));
    toggle(&mut s, json!(["Nice"]));
    assert_eq!(total(&s), json!(2 + 44));
    toggle(&mut s, json!(["Nice", 2025]));
    assert_eq!(total(&s), json!(2 + 4));
    toggle(&mut s, json!(["Nice", 2025, "Mar"]));
    assert_eq!(total(&s), json!(2 + 4 + 32));
    let paths = visual(&s, "s")["slicer"]["paths"].clone();
    assert_eq!(paths.as_array().map(Vec::len), Some(5), "{paths}");
}

#[test]
fn a_choice_at_a_lower_level_is_kept_with_a_bookmark_and_for_the_next_visit() {
    let mut s = session(&YEAR_MONTH);
    toggle(&mut s, json!([2025]));
    toggle(&mut s, json!([2025, "Jan"]));
    assert_eq!(total(&s), json!(48));
    // a bookmark holds the page shown
    run(&mut s, "view.interact", json!({"action": "page", "page": "Main"}));
    run(&mut s, "bookmark.capture", json!({"display_name": "B"}));
    act(&mut s, json!({"action": "slicer_clear"}));
    assert_eq!(total(&s), json!(63));
    run(
        &mut s,
        "view.interact",
        json!({"action": "bookmark", "bookmark": "B"}),
    );
    assert_eq!(total(&s), json!(48));
    // and the next click goes on from it
    toggle(&mut s, json!([2025, "Jan"]));
    assert_eq!(total(&s), json!(56));
}

#[test]
fn an_item_opens_in_this_view_alone() {
    let mut s = session(&YEAR_MONTH);
    let stored = s.report.clone();
    assert_eq!(visual(&s, "s")["slicer"]["open"], Value::Null);
    act(
        &mut s,
        json!({"action": "slicer_open", "path": [2024], "open": true}),
    );
    assert_eq!(visual(&s, "s")["slicer"]["open"]["toggled"], json!([[2024]]));
    assert_eq!(total(&s), json!(63), "opening chooses nothing");
    act(
        &mut s,
        json!({"action": "slicer_open", "path": [2024], "open": false}),
    );
    assert_eq!(visual(&s, "s")["slicer"]["open"], Value::Null);
    assert_eq!(s.report, stored);
    for bad in [json!([2024, "Jan"]), json!([]), json!([[1]]), json!([1, 2, 3])] {
        let p = json!({"action": "slicer_open", "page": "Main", "visual": "s", "path": bad, "open": true});
        assert!(s.execute("view.interact", &p).is_err(), "{p}");
    }
}

#[test]
fn a_window_counts_the_items_of_an_open_one() {
    // 40 groups of 60 items each: 2,400 rows, more than the snapshot gives
    let mut s = Session::new();
    let m = r#"let N = List.Transform({0..2399}, each {"G" & Text.PadStart(Text.From(Number.IntegerDivide(_, 60)), 2, "0"), _}) in #table({"G", "N"}, N)"#;
    let steps = [
        ("model.new", json!({"name": "Big"})),
        (
            "table.add",
            json!({"name": "Big", "partition": {"source_type": "m", "expression": m}}),
        ),
        (
            "column.add",
            json!({"table": "Big", "name": "G", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Big", "name": "N", "data_type": "int64"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
        (
            "visual.add",
            json!({"page": "Main", "visual_type": "slicer", "x": 0, "y": 0, "width": 200, "height": 300,
                   "fields": [{"role": "Values", "field": "Big[G]"}, {"role": "Values", "field": "Big[N]"}]}),
        ),
    ];
    for (id, p) in steps {
        run(&mut s, id, p);
    }
    s.report.as_mut().unwrap().pages.iter_mut().for_each(|p| {
        p.visuals.iter_mut().for_each(|v| v.name = "s".into());
    });
    let window = |s: &mut Session, offset: usize, limit: usize| {
        let p = json!({"page": "Main", "visual": "s", "offset": offset, "limit": limit});
        let d = run(
            s,
            "view.interact",
            json!({"action": "rows", "page": "Main", "visual": "s",
                                               "offset": offset, "limit": limit}),
        )["rows"]["data"]
            .clone();
        assert_eq!(d["status"], "ok", "{p} {d}");
        d
    };
    assert_eq!(window(&mut s, 0, 1000)["categories"]["all"], 40);
    act(
        &mut s,
        json!({"action": "slicer_open", "path": ["G01"], "open": true}),
    );
    // G00, G01, its 60 items, G02…
    let d = window(&mut s, 0, 1000);
    assert_eq!(d["categories"]["all"], 100, "{}", d["categories"]);
    // from the middle of the open one: 30 is the 29th item under it, which is the first row
    let d = window(&mut s, 30, 5);
    assert_eq!(d["categories"]["offset"], 30);
    assert_eq!(d["categories"]["within"], 1, "{}", d["categories"]);
    let rows: Vec<i64> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r[1].as_i64())
        .collect();
    assert_eq!(rows, (88..93).collect::<Vec<i64>>());
}

/// Places whose names have accents, a slicer `s` of them.
fn places() -> Session {
    let mut s = Session::new();
    let m = r##"#table({"Town"}, {{"Évreux"}, {"Łódź"}, {"Paris"}, {"مَدرَسة"}})"##;
    for (id, p) in [
        ("model.new", json!({"name": "Places"})),
        (
            "table.add",
            json!({"name": "P", "partition": {"source_type": "m", "expression": m}}),
        ),
        (
            "column.add",
            json!({"table": "P", "name": "Town", "data_type": "string"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
        (
            "visual.add",
            json!({"page": "Main", "visual_type": "slicer", "x": 0, "y": 0, "width": 200, "height": 300,
                              "fields": [{"role": "Values", "field": "P[Town]"}]}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let page = s
        .report
        .as_mut()
        .unwrap()
        .pages
        .iter_mut()
        .find(|p| p.display_name == "Main");
    page.unwrap().visuals[0].name = "s".into();
    s
}

/// G517: a search finds a name typed without its accents or its vowel marks; what is chosen is its exact text.
#[test]
fn a_search_finds_a_name_without_its_marks() {
    let mut s = places();
    for (typed, name) in [
        ("evreux", "Évreux"),
        ("LODZ", "Łódź"),
        ("مدرسة", "مَدرَسة"),
        ("évr", "Évreux"),
    ] {
        let values = run(
            &mut s,
            "column.values",
            json!({"table": "P", "column": "Town", "search": typed}),
        );
        assert_eq!(values["values"], json!([name]), "{typed}");
        let rows = run(
            &mut s,
            "visual.rows",
            json!({"page": "Main", "visual": "s", "search": typed}),
        );
        assert_eq!(rows["data"]["rows"], json!([[name]]), "{typed}");
    }
    act(&mut s, json!({"action": "slicer_toggle", "value": "Evreux"}));
    assert_eq!(visual(&s, "s")["slicer"]["selected"], json!(["Evreux"]));
}

/// G55: a bookmark holds the text of a slicer's search box, and its absence, and gives it back to the view and to
/// the report.
#[test]
fn a_bookmark_keeps_a_slicers_search() {
    let mut s = places();
    let set = |s: &mut Session, text: Option<&str>| {
        let v = &mut s
            .report
            .as_mut()
            .unwrap()
            .pages
            .iter_mut()
            .find(|p| p.display_name == "Main")
            .unwrap()
            .visuals[0];
        let yes = json!({"expr": {"Literal": {"Value": "true"}}});
        let mut props = json!({"selfFilterEnabled": yes});
        if let Some(t) = text {
            let column =
                json!({"Column": {"Expression": {"SourceRef": {"Source": "p"}}, "Property": "Town"}});
            let cond =
                json!({"Contains": {"Left": column, "Right": {"Literal": {"Value": format!("'{t}'")}}}});
            props["selfFilter"] = json!({"filter": {"Version": 2, "From": [{"Name": "p", "Entity": "P", "Type": 0}],
                                                    "Where": [{"Condition": cond}]}});
        }
        v.visual_extra
            .insert("objects".into(), json!({"general": [{"properties": props}]}));
        s.revision += 1;
    };
    let search = |s: &Session| visual(s, "s")["slicer"]["search"].clone();
    // a bookmark holds the page shown
    run(&mut s, "view.interact", json!({"action": "page", "page": "Main"}));
    run(&mut s, "bookmark.capture", json!({"display_name": "All"}));
    set(&mut s, Some("vreux"));
    assert_eq!(search(&s), json!("vreux"));
    run(&mut s, "bookmark.capture", json!({"display_name": "One"}));
    set(&mut s, None);
    run(&mut s, "bookmark.capture", json!({"display_name": "None"}));
    run(
        &mut s,
        "view.interact",
        json!({"action": "bookmark", "bookmark": "One"}),
    );
    assert_eq!(search(&s), json!("vreux"));
    assert_eq!(visual(&s, "s")["data"]["rows"], json!([["Évreux"]]));
    // an item chosen keeps it
    act(&mut s, json!({"action": "slicer_toggle", "value": "Évreux"}));
    assert_eq!(search(&s), json!("vreux"));
    run(
        &mut s,
        "view.interact",
        json!({"action": "bookmark", "bookmark": "None"}),
    );
    assert_eq!(search(&s), Value::Null);
    // into the report
    run(&mut s, "view.interact", json!({"action": "reset"}));
    run(&mut s, "bookmark.apply", json!({"bookmark": "One"}));
    assert_eq!(search(&s), json!("vreux"));
}
