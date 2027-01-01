//! `report.turn_for_desktop` (G256 stage 2): the file is turned with Desktop's settings, reading it
//! gives the author's report to the byte, an edit or a copy made in Desktop is kept, the option off
//! changes nothing, and each save lists what Desktop leaves from left to right.

use serde_json::{Value, json};

use super::*;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

type Docs = Vec<(String, Vec<u8>)>;

/// Every type of visual with rules, and some without: type, fields.
const KINDS: &[(&str, &[(&str, &str)])] = &[
    (
        "tableEx",
        &[("Values", "T[K]"), ("Values", "T[D]"), ("Values", "Sum(T[N])")],
    ),
    ("pivotTable", &[("Rows", "T[K]"), ("Values", "Sum(T[N])")]),
    ("clusteredBarChart", &[("Category", "T[K]"), ("Y", "Sum(T[N])")]),
    (
        "clusteredColumnChart",
        &[("Category", "T[K]"), ("Series", "T[L]"), ("Y", "Sum(T[N])")],
    ),
    (
        "columnChart",
        &[("Category", "T[N]"), ("Series", "T[L]"), ("Y", "Sum(T[N])")],
    ),
    ("lineChart", &[("Category", "T[D]"), ("Y", "Sum(T[N])")]),
    ("areaChart", &[("Category", "T[K]"), ("Y", "Sum(T[N])")]),
    (
        "lineClusteredColumnComboChart",
        &[("Category", "T[K]"), ("Y", "Sum(T[N])"), ("Y2", "Avg(T[N])")],
    ),
    (
        "scatterChart",
        &[("Category", "T[K]"), ("X", "Sum(T[N])"), ("Y", "Avg(T[N])")],
    ),
    ("pieChart", &[("Category", "T[K]"), ("Y", "Sum(T[N])")]),
    ("cardVisual", &[("Data", "Sum(T[N])"), ("Data", "Avg(T[N])")]),
    ("listSlicer", &[("Values", "T[K]")]),
    ("slicer", &[("Values", "T[K]")]),
    ("card", &[("Values", "Sum(T[N])")]),
    ("treemap", &[("Group", "T[K]"), ("Values", "Sum(T[N])")]),
];

/// A model in Hebrew and a page "Main" read from right to left, with one visual of each of
/// [`KINDS`] and a text box.
fn report() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M", "culture": "he-IL"}));
    let rows = "#table(type table [K = text, L = text, N = number, D = date], {})";
    run(
        &mut s,
        "table.add",
        json!({"name": "T", "partition": {"source_type": "m", "expression": rows}}),
    );
    for (name, kind) in [
        ("K", "string"),
        ("L", "string"),
        ("N", "double"),
        ("D", "dateTime"),
    ] {
        let p = json!({"table": "T", "name": name, "data_type": kind});
        run(&mut s, "column.add", p);
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    for (i, (kind, fields)) in KINDS.iter().enumerate() {
        let fields: Vec<Value> = fields
            .iter()
            .map(|(r, f)| json!({"role": r, "field": f}))
            .collect();
        let (x, y) = (10.3 + 200.0 * (i % 5) as f64, 150 * (i / 5));
        run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": kind, "x": x, "y": y, "width": 180.1, "height": 140,
                   "fields": fields}),
        );
    }
    run(
        &mut s,
        "textbox.add",
        json!({"page": "Main", "x": 0, "y": 600, "width": 300, "height": 60, "text": "שלום 2026"}),
    );
    run(
        &mut s,
        "page.set_direction",
        json!({"page": "Main", "direction": "rtl"}),
    );
    // as opened from a file: the fields are in each visual's query
    let docs = bicraft_pbir::write_documents(s.report.as_ref().unwrap());
    s.report = Some(bicraft_pbir::read_documents(&docs).unwrap());
    s
}

fn turn(s: &mut Session) -> Value {
    run(s, "report.turn_for_desktop", json!({"on": true}))
}

fn main_page(r: &Report) -> &Page {
    r.pages.iter().find(|p| p.display_name == "Main").unwrap()
}

fn main_mut(r: &mut Report) -> &mut Page {
    r.pages.iter_mut().find(|p| p.display_name == "Main").unwrap()
}

fn of<'a>(r: &'a Report, kind: &str) -> &'a Visual {
    let is = |v: &&Visual| v.visual_type.as_deref() == Some(kind);
    main_page(r).visuals.iter().find(is).unwrap()
}

fn of_mut<'a>(r: &'a mut Report, kind: &str) -> &'a mut Visual {
    let is = |v: &&mut Visual| v.visual_type.as_deref() == Some(kind);
    main_mut(r).visuals.iter_mut().find(is).unwrap()
}

/// The literal of `property` in the first entry of `object`.
fn value<'a>(v: &'a Visual, group: usize, object: &str, property: &str) -> Option<&'a str> {
    let e = v.visual_extra.get(GROUPS[group])?.get(object)?.get(0)?;
    literal(e.get("properties")?.get(property)?)
}

fn set(v: &mut Visual, group: usize, object: &str, property: &str, to: &str) {
    let at = At {
        group,
        object,
        property,
        selector: &Value::Null,
    };
    if put(v, &at, to).is_none() {
        at.properties(v).unwrap().insert(property.into(), expr(to));
    }
}

/// The report as `s` writes it in a file, as read by another tool.
fn written(s: &Session) -> Report {
    let r = for_file(s.report.as_ref().unwrap(), s.model.as_ref());
    bicraft_pbir::read_documents(&bicraft_pbir::write_documents(&r)).unwrap()
}

/// [`written`], saved unchanged by the other tool and read by BIcraft.
fn read_back(r: &Report) -> Report {
    from_file(bicraft_pbir::read_documents(&bicraft_pbir::write_documents(r)).unwrap())
}

fn assert_same_docs(a: &Docs, b: &Docs) {
    assert_eq!(a.len(), b.len());
    for ((name, x), (other, y)) in a.iter().zip(b) {
        assert_eq!(name, other);
        assert_eq!(String::from_utf8_lossy(x), String::from_utf8_lossy(y), "{name}");
    }
}

/// What an author may have set: values of their own on either side, empty lists and objects, a
/// sort, the default sort, and a query left behind by an edit.
fn dress(r: &mut Report) {
    set(
        of_mut(r, "clusteredBarChart"),
        0,
        "valueAxis",
        "invertAxis",
        "true",
    );
    set(of_mut(r, "clusteredBarChart"), 0, "legend", "position", "'Left'");
    let columns = of_mut(r, "clusteredColumnChart");
    set(columns, 0, "legend", "position", "'BottomCenter'");
    set(columns, 1, "title", "text", "'מכירות 2026'");
    set(columns, 1, "title", "alignment", "'center'");
    let field = columns.visual_extra["query"]["queryState"]["Y"]["projections"][0]["field"].clone();
    columns.visual_extra["query"]["sortDefinition"] =
        json!({"isDefaultSort": true, "sort": [{"field": field, "direction": "Descending"}]});
    let line = of_mut(r, "lineChart");
    line.visual_extra
        .insert("objects".into(), json!({"valueAxis": []}));
    line.visual_extra
        .insert("visualContainerObjects".into(), json!({}));
    line.extra.insert("annotations".into(), json!([]));
    let table = of_mut(r, "tableEx");
    table.visual_extra.insert(
        "objects".into(),
        json!({"columnFormatting": [{"properties": {"alignment": expr("'Center'")}, "selector": {"metadata": "T.K"}},
                                    {"properties": {}, "selector": {"metadata": "T.D"}},
                                    {"properties": {"alignment": expr("'Auto'")}, "selector": {"metadata": "Sum(T.N)"}}]}),
    );
    table
        .extra
        .insert("annotations".into(), json!([{"name": "theirs", "value": "kept"}]));
    set(of_mut(r, "scatterChart"), 1, "subTitle", "alignment", "'right'");
    let card = of_mut(r, "cardVisual");
    card.fields.push(card.fields[0].clone());
    card.fields.remove(0);
}

#[test]
fn turned_and_back_a_report_is_the_same_to_the_byte() {
    let mut s = report();
    dress(s.report.as_mut().unwrap());
    turn(&mut s);
    let author = bicraft_pbir::write_documents(s.report.as_ref().unwrap());
    let file = written(&s);
    assert_same_docs(&author, &bicraft_pbir::write_documents(&read_back(&file)));
    // turned means changed, each visual and its place
    let before = &main_page(s.report.as_ref().unwrap()).visuals;
    for (a, t) in before.iter().zip(&main_page(&file).visuals) {
        assert!((a.position.x - t.position.x).abs() > 1.0, "{:?}", a.visual_type);
        assert!(a.visual_extra != t.visual_extra, "{:?}", a.visual_type);
    }
    // a sort by value is turned too, and is no longer one Desktop may choose again
    let sorted = &of(&file, "clusteredColumnChart").visual_extra["query"]["sortDefinition"];
    assert_eq!(
        (&sorted["sort"][0]["direction"], &sorted["isDefaultSort"]),
        (&json!("Ascending"), &json!(false))
    );
    // a number's `Auto` is its right
    let columns = &of(&file, "tableEx").visual_extra["objects"]["columnFormatting"];
    assert_eq!(literal(&columns[2]["properties"]["alignment"]), Some("'Left'"));
    // turning what is read back gives the same file again
    let again = for_file(&read_back(&file), s.model.as_ref()).into_owned();
    assert_same_docs(
        &bicraft_pbir::write_documents(&file),
        &bicraft_pbir::write_documents(&again),
    );
    let issues = |r: &Report| bicraft_pbir::validate_documents(&bicraft_pbir::write_documents(r));
    let (a, t) = (issues(s.report.as_ref().unwrap()), issues(&file));
    assert_eq!(a.len(), t.len(), "{t:?}");
}

#[test]
fn each_visual_is_turned_with_the_settings_desktop_has() {
    let mut s = report();
    turn(&mut s);
    let author = s.report.clone().unwrap();
    let file = written(&s);
    // a table: its columns from the other side, its rows in the author's order
    let refs = |r: &Report, kind: &str| -> Vec<String> {
        query_refs(of(r, kind)).into_iter().map(|(q, _)| q).collect()
    };
    for kind in ["tableEx", "cardVisual"] {
        let mut turned = refs(&file, kind);
        turned.reverse();
        assert_eq!(turned, refs(&author, kind));
    }
    let table = of(&file, "tableEx");
    let sort = &table.visual_extra["query"]["sortDefinition"]["sort"];
    let first = &of(&author, "tableEx").visual_extra["query"]["queryState"]["Values"]["projections"][0];
    assert_eq!(
        (&sort[0]["field"], &sort[0]["direction"]),
        (&first["field"], &json!("Ascending"))
    );
    let aligned = |name: &str| {
        let list = table.visual_extra["objects"]["columnFormatting"]
            .as_array()
            .unwrap();
        let e = list
            .iter()
            .find(|e| e["selector"]["metadata"].as_str().unwrap().contains(name));
        literal(&e.unwrap()["properties"]["alignment"]).unwrap()
    };
    assert_eq!((aligned("T.K"), aligned("T.N")), ("'Right'", "'Left'"));
    // bars: the value axis inverted; categories that are texts sorted the other way, others inverted
    let descending = |kind: &str| {
        let q = &of(&file, kind).visual_extra["query"];
        q.pointer("/sortDefinition/sort/0/direction") == Some(&json!("Descending"))
    };
    let inverted = |kind: &str, axis: &str| value(of(&file, kind), 0, axis, "invertAxis") == Some("true");
    assert!(inverted("clusteredBarChart", "valueAxis") && !descending("clusteredBarChart"));
    for kind in [
        "clusteredColumnChart",
        "areaChart",
        "lineClusteredColumnComboChart",
        "pieChart",
    ] {
        assert!(descending(kind) && !inverted(kind, "categoryAxis"), "{kind}");
    }
    for kind in ["columnChart", "lineChart", "scatterChart"] {
        assert!(!descending(kind) && inverted(kind, "categoryAxis"), "{kind}");
        assert_eq!(
            value(of(&file, kind), 0, "valueAxis", "switchAxisPosition"),
            Some("true")
        );
    }
    assert_eq!(
        value(
            of(&file, "clusteredColumnChart"),
            0,
            "layout",
            "seriesOrderReversed"
        ),
        Some("true")
    );
    // a legend only where there is one; titles everywhere, never a text
    let legend = value(of(&file, "columnChart"), 0, "legend", "position");
    assert!(legend.unwrap().ends_with("Right'"), "{legend:?}");
    assert_eq!(value(of(&file, "lineChart"), 0, "legend", "position"), None);
    for (kind, _) in KINDS {
        let v = of(&file, kind);
        for object in ["title", "subTitle"] {
            assert_eq!(value(v, 1, object, "alignment"), Some("'right'"), "{kind}");
            assert_eq!(value(v, 1, object, "text"), None);
        }
    }
    // the author's texts, not the data's
    let runs = |r: &Report| {
        let mut v = of(r, "textbox").clone();
        let p = paragraphs(&mut v).unwrap()[0].clone();
        (
            p["textRuns"][0]["value"].as_str().unwrap().to_string(),
            p[PARAGRAPH_SIDE].clone(),
        )
    };
    let (text, side) = runs(&file);
    assert_eq!(text, format!("{EMBED}{}{EMBED_END}", runs(&author).0));
    assert_eq!(side, json!("right"));
}

/// What bookmarks and the phone layout keep of a visual is turned with it, also what Desktop adds to the
/// turned file, and is the author's again when BIcraft reads it.
#[test]
fn bookmarks_and_phone_layouts_are_turned_with_their_visual() {
    let mut s = report();
    let column = of(s.report.as_ref().unwrap(), "clusteredColumnChart")
        .name
        .clone();
    let phone = json!({"page": "Main", "visual": column, "x": 12, "y": 0, "width": 150, "height": 120});
    run(&mut s, "visual.mobile", phone);
    turn(&mut s);
    let r = s.report.as_mut().unwrap();
    let page = main_page(r).name.clone();
    let path = format!("definition/pages/{page}/visuals/{column}/mobile.json");
    let file_of = |r: &mut Report| -> usize { r.resources.iter().position(|x| x.path == path).unwrap() };
    let at = file_of(r);
    let mut doc: Value = serde_json::from_slice(&r.resources[at].bytes).unwrap();
    doc["objects"] = json!({"legend": [{"properties": {"position": expr("'Left'")}}]});
    r.resources[at].bytes = serde_json::to_vec_pretty(&doc).unwrap();
    let kept = |side: &str, direction: u64| {
        json!({"singleVisual": {
            "orderBy": [{"Direction": direction, "Expression": {"Column": {}}}],
            "objects": {"merge": {"valueAxis": [{"properties": {"switchAxisPosition": expr("false")}}]}},
            "visualContainerObjects": {"merge": {"title": [{"properties": {"alignment": expr(side)}}]}}
        }})
    };
    let bookmark = |name: &str, state: Value| bicraft_report::NamedDocument {
        name: name.into(),
        document: std::sync::Arc::new(json!({"name": name, "displayName": name, "explorationState": {
            "activeSection": page, "sections": {page.as_str(): {"visualContainers": {column.as_str(): state}}}}})),
    };
    r.bookmarks.push(bookmark("b1", kept("'left'", 1)));
    let author = bicraft_pbir::write_documents(r);

    let mut file = written(&s);
    let state = |r: &Report, i: usize| {
        let sections = &r.bookmarks[i].document["explorationState"]["sections"];
        sections[page.as_str()]["visualContainers"][column.as_str()].clone()
    };
    let mut turned = kept("'right'", 2);
    turned["singleVisual"]["objects"]["merge"]["valueAxis"][0]["properties"]["switchAxisPosition"] =
        expr("true");
    assert_eq!(state(&file, 0), turned);
    let at = file_of(&mut file);
    let phone: Value = serde_json::from_slice(&file.resources[at].bytes).unwrap();
    assert_eq!(phone["position"]["x"], json!(324 - 12 - 150));
    let side = &phone["objects"]["legend"][0]["properties"]["position"];
    assert_eq!(literal(side), Some("'Right'"));
    assert_same_docs(&author, &bicraft_pbir::write_documents(&read_back(&file)));

    // a bookmark made in Desktop keeps the turned visual
    file.bookmarks.push(bookmark("b2", turned));
    assert_eq!(state(&read_back(&file), 1), kept("'left'", 1));
    // and a file written before they were turned is read as it is
    for v in &mut main_mut(&mut file).visuals {
        let mut record = take(&mut v.extra, &mut v.visual_extra, VISUAL_MARK).unwrap();
        record.shift_remove(STATES);
        keep(Some(&mut v.extra), Some(&mut v.visual_extra), VISUAL_MARK, record);
    }
    let as_written = state(&file, 0);
    assert_eq!(state(&from_file(file), 0), as_written);
}

/// A measure that gives texts is aligned as they are, whether the model says so or its DAX does.
#[test]
fn a_measure_that_gives_texts_is_aligned_as_a_text() {
    let mut s = report();
    for (name, dax) in [
        ("Words", "FORMAT(SUM(T[N]), \"0\") & \" kg\""),
        ("Count", "COUNTROWS(T)"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": dax}),
        );
        let model = s.model.as_ref().unwrap();
        let f = FieldRef::Measure {
            table: "T".into(),
            measure: name.into(),
        };
        let side = if name == "Words" { "'Right'" } else { "'Left'" };
        assert_eq!(rules::column_written(&f, Some(model)), side, "{name}");
    }
}

/// Off, nothing of the file changes; and only what reads from right to left is turned.
#[test]
fn the_option_off_leaves_the_file_as_it_is() {
    let mut s = report();
    let author = s.report.clone().unwrap();
    assert!(matches!(for_file(&author, s.model.as_ref()), Cow::Borrowed(_)));
    assert!(from_file(author.clone()) == author);
    let before = bicraft_pbir::write_documents(&author);
    turn(&mut s);
    let table = of(&author, "tableEx").name.clone();
    run(
        &mut s,
        "page.set_direction",
        json!({"page": "Main", "visual": table, "direction": "ltr"}),
    );
    let r = s.report.clone().unwrap();
    let file = written(&s);
    let (a, t) = (of(&r, "tableEx"), of(&file, "tableEx"));
    assert_eq!(a.visual_extra["query"], t.visual_extra["query"]);
    assert_eq!(value(t, 1, "title", "alignment"), None);
    // its place is the page's
    assert!(t.position.x > a.position.x);
    run(
        &mut s,
        "page.set_direction",
        json!({"page": "Main", "visual": table, "direction": "none"}),
    );
    run(&mut s, "report.turn_for_desktop", json!({"on": false}));
    assert_same_docs(&before, &bicraft_pbir::write_documents(&written(&s)));
}

/// What was changed in Desktop is the new choice, read on its other side; the rest is the author's.
#[test]
fn an_edit_made_in_desktop_is_kept() {
    let mut s = report();
    turn(&mut s);
    let author = s.report.clone().unwrap();
    let mut file = written(&s);
    let width = main_page(&file).width;

    let moved = of_mut(&mut file, "pieChart");
    moved.position.x = 5.0;
    let moved_width = moved.position.width;
    set(
        of_mut(&mut file, "columnChart"),
        0,
        "legend",
        "position",
        "'Left'",
    );
    // reset there: Desktop shows its default, the left
    of_mut(&mut file, "scatterChart").visual_extra["visualContainerObjects"]
        .as_object_mut()
        .unwrap()
        .shift_remove("title");
    let area = of_mut(&mut file, "areaChart");
    flip_sort(area.visual_extra.get_mut("query").unwrap()).unwrap();
    let table = of_mut(&mut file, "tableEx");
    let list = &mut table.visual_extra["query"]["queryState"]["Values"]["projections"];
    list.as_array_mut().unwrap().remove(0);
    let kept: Vec<Value> = list.as_array().unwrap().clone();
    table.fields = query::derive(table.visual_extra.get("query"));

    let back = read_back(&file);
    assert!((of(&back, "pieChart").position.x - (width - 5.0 - moved_width)).abs() < SAME_PLACE);
    assert_eq!(
        value(of(&back, "columnChart"), 0, "legend", "position"),
        Some("'Right'")
    );
    assert_eq!(
        value(of(&back, "scatterChart"), 1, "title", "alignment"),
        Some("'right'")
    );
    let sort = &of(&back, "areaChart").visual_extra["query"]["sortDefinition"]["sort"][0];
    assert_eq!(sort["direction"], json!("Descending"));
    let mut now = of(&back, "tableEx").visual_extra["query"]["queryState"]["Values"]["projections"]
        .as_array()
        .unwrap()
        .clone();
    now.reverse();
    assert_eq!(now, kept);
    // and nothing else moved
    for kind in ["clusteredBarChart", "listSlicer", "card", "lineChart"] {
        assert!(of(&back, kind) == of(&author, kind), "{kind}");
    }
    // the next file shows Desktop what its user left there
    let again = for_file(&back, s.model.as_ref()).into_owned();
    assert_eq!(
        value(of(&again, "columnChart"), 0, "legend", "position"),
        Some("'Left'")
    );
    assert_eq!(
        value(of(&again, "scatterChart"), 1, "title", "alignment"),
        Some("'left'")
    );
    assert!((of(&again, "pieChart").position.x - 5.0).abs() < SAME_PLACE);
}

/// Desktop leaves the annotations out of what it copies and changes a visual's type under its
/// settings: neither is turned twice, and a visual added there stays where it was put.
#[test]
fn a_copy_a_changed_type_and_a_new_visual_are_read_once() {
    let mut s = report();
    turn(&mut s);
    let author = s.report.clone().unwrap();
    let mut file = written(&s);
    file.extra.shift_remove("annotations");
    let page = main_mut(&mut file);
    page.extra.shift_remove("annotations");
    for v in &mut page.visuals {
        v.extra.shift_remove("annotations");
    }
    let copy = page.clone();
    let back = read_back(&file);
    assert!(on(&back), "the option is read from what is turned");
    for (kind, _) in KINDS {
        let (a, b) = (of(&author, kind), of(&back, kind));
        assert!(
            a.visual_extra == b.visual_extra && a.position == b.position,
            "{kind}"
        );
    }

    // on a page read from left to right, a pasted visual keeps the place it was given
    let mut table = copy
        .visuals
        .iter()
        .find(|v| v.visual_type.as_deref() == Some("tableEx"))
        .unwrap()
        .clone();
    table.name = "pasted".into();
    let place = table.position;
    let first = file.pages.iter().position(|p| p.display_name != "Main").unwrap();
    file.pages[first].visuals.push(table);
    // and one added to the turned page is read across it
    let new = Visual {
        name: "added".into(),
        visual_type: Some("card".into()),
        position: bicraft_report::Position {
            x: 0.0,
            width: 100.0,
            height: 50.0,
            ..Default::default()
        },
        ..Default::default()
    };
    main_mut(&mut file).visuals.push(new);
    of_mut(&mut file, "clusteredBarChart").visual_type = Some("clusteredColumnChart".into());
    let bar = of(&author, "clusteredBarChart");
    let back = read_back(&file);
    let pasted = back.pages[first].visual("pasted").unwrap();
    assert_eq!(pasted.position, place);
    assert_eq!(
        pasted.visual_extra["query"],
        of(&author, "tableEx").visual_extra["query"]
    );
    let page = main_page(&back);
    assert!((page.visual("added").unwrap().position.x - (page.width - 100.0)).abs() < SAME_PLACE);
    let changed = page.visual(&bar.name).unwrap();
    assert_eq!(changed.visual_extra, bar.visual_extra);
}

/// Through real files: both kinds read back as the author's, turned on disk, and the save names what
/// stays. A change of the model alone turns the file anew.
#[test]
fn saved_files_are_turned_and_their_saves_say_what_stays() {
    let dir = TempDir::new("turn");
    for ext in ["pbip", "pbix"] {
        let mut s = report();
        let path = dir.path().join(format!("R.{ext}"));
        run(&mut s, "file.save_as", json!({"path": path}));
        let out = turn(&mut s);
        assert_eq!((&out["on"], &out["changed"]), (&json!(true), &json!(true)));
        let author = s.report.clone().unwrap();
        let out = run(&mut s, "file.save", json!({}));
        assert!(
            s.report.as_ref() == Some(&author),
            "{ext}: the session keeps the author's"
        );
        let stays = |kind: &str| {
            let list = out["not_turned"].as_array().unwrap();
            list.iter().find(|x| x["type"] == json!(kind)).cloned()
        };
        for (kind, instead) in [
            ("pivotTable", "BIcraft Matrix"),
            ("slicer", "BIcraft List slicer"),
            ("card", "BIcraft Card"),
        ] {
            let x = stays(kind).unwrap();
            assert_eq!(x["whole"], json!(true));
            assert!(x["instead"].as_str().unwrap().contains(instead), "{x}");
        }
        assert!(stays("clusteredBarChart").is_none() && stays("textbox").is_none());
        assert_eq!(stays("tableEx").unwrap()["whole"], json!(false));
        let warned = out["warnings"].to_string();
        assert!(
            warned.contains("pivotTable") && !warned.contains("will show this report"),
            "{warned}"
        );

        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": path}));
        assert!(back.report.as_ref() == Some(&author), "{ext}");
        let on_disk = |s: &Session| match s.source.as_ref().unwrap() {
            crate::Source::Package { package, .. } => bicraft_pbix::read_report(package).unwrap(),
            crate::Source::Project { project, .. } => bicraft_pbip::read_report(project).unwrap(),
            crate::Source::Bim { .. } => panic!("no report"),
        };
        assert_eq!(
            value(
                of(&on_disk(&back), "areaChart"),
                0,
                "valueAxis",
                "switchAxisPosition"
            ),
            Some("true")
        );

        // comparing files compares the authors' reports, whichever way they are stored
        let plain = dir.path().join(format!("Plain.{ext}"));
        run(&mut s, "report.turn_for_desktop", json!({"on": false}));
        run(&mut s, "file.save_as", json!({"path": plain}));
        let diff = run(
            &mut s,
            "file.diff",
            json!({"a": plain, "b": path, "scope": "report"}),
        );
        assert!(!diff.to_string().contains("tableEx"), "{diff}");
        // a PBIX with data keeps its culture
        if ext == "pbix" {
            continue;
        }
        run(
            &mut back,
            "page.set_direction",
            json!({"page": "Main", "direction": "auto"}),
        );
        run(&mut back, "file.save", json!({}));
        assert!(main_page(&on_disk(&back)).extra.to_string_has(RECORD));
        run(&mut back, "model.set", json!({"culture": "en-US"}));
        assert!(!back.report_dirty);
        run(&mut back, "file.save", json!({}));
        assert!(
            !main_page(&on_disk(&back)).extra.to_string_has(RECORD),
            "{ext}: English again"
        );
    }
}

trait Has {
    fn to_string_has(&self, text: &str) -> bool;
}
impl Has for Properties {
    fn to_string_has(&self, text: &str) -> bool {
        Value::Object(self.clone()).to_string().contains(text)
    }
}

/// Records of any shape are read without a panic, and never past what they name.
#[test]
fn hostile_records_do_no_harm() {
    let mut s = report();
    turn(&mut s);
    let file = written(&s);
    let bad = [
        "",
        "[]",
        "{}",
        "{\"s\":[[]]}",
        "{\"s\":[[9,\"a\",\"b\",null,1,\"x\"]],\"o\":99,\"f\":\"Y\",\"x\":\"no\"}",
        "{\"s\":[[0,\"query\",\"x\",null,4,\"'Left'\"],[1,\"title\",\"alignment\",7,4,\"'right'\"]],\"o\":3}",
        "{\"m\":4,\"a\":1,\"p\":[1,2,3,4],\"w\":\"tsp\",\"f\":\"Values\"}",
    ];
    for text in bad {
        let mut f = file.clone();
        for v in &mut main_mut(&mut f).visuals {
            drop_annotation(&mut v.extra, RECORD, true);
            add_annotation(&mut v.extra, RECORD, text);
        }
        let back = from_file(f);
        assert_eq!(main_page(&back).visuals.len(), main_page(&file).visuals.len());
        assert!(!main_page(&back).visuals[0].extra.to_string_has(RECORD));
    }
    for ids in [
        vec!["1/2:a"],
        vec!["1/1:%"],
        vec!["x"],
        vec!["0/0:"],
        vec!["1/1:%7B%7D", "3/9:q"],
        vec!["1/1:é%FF"],
    ] {
        let list: Vec<Value> = ids
            .iter()
            .map(|i| json!({"selector": {"id": format!("{MARK}{i}")}, "properties": {}}))
            .collect();
        assert!(marked(&list).is_none(), "{ids:?}");
    }
    let long = "é\"".repeat(2000);
    assert_eq!(marked(&marks(&long)).as_deref(), Some(long.as_str()));
}
