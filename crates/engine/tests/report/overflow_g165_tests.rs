//! Visuals whose content overflows against what Power BI Desktop 2.161.851.0 drew
//! (`tests/desktop/overflow_g165.json`, docs/render.md "What Desktop drew of overflowing
//! visuals", gap G165): how many text categories a column or line chart shows before it scrolls
//! and the top of its value axis, and how many points a line over a continuous axis keeps.

use serde_json::{Value, json};

use bicraft_engine::Session;

fn corpus() -> Value {
    serde_json::from_str(include_str!("../desktop/overflow_g165.json")).unwrap()
}

fn run(s: &mut Session, id: &str, params: &Value) -> Value {
    s.execute(id, params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn n(v: &Value, k: &str) -> usize {
    v[k].as_u64().unwrap() as usize
}

fn add_table(s: &mut Session, name: &str, m: &str, cols: &[(&str, &str)]) {
    run(
        s,
        "table.add",
        &json!({"name": name, "partition": {"source_type": "m", "expression": m}}),
    );
    for (c, t) in cols {
        run(
            s,
            "column.add",
            &json!({"table": name, "name": c, "data_type": t, "summarize_by": "none"}),
        );
    }
}

/// `n` text categories K0001… whose value `Y` rises from 1 to `n`, as the corpus' report.
fn cats_table(s: &mut Session, n: usize) -> String {
    let name = format!("C{n}");
    let m = format!(
        r#"let t = Table.FromColumns({{List.Numbers(1, {n})}}, {{"I"}}),
            k = Table.AddColumn(t, "K", each "K" & Text.PadStart(Text.From([I]), 4, "0"))
        in Table.AddColumn(k, "Y", each [I])"#
    );
    add_table(s, &name, &m, &[("I", "int64"), ("K", "string"), ("Y", "int64")]);
    name
}

/// The number a value-axis label stands for ("1,000", "200"); `None` for other texts.
fn label_number(t: &str) -> Option<f64> {
    let t = t.trim().replace([',', '\u{a0}', ' '], "");
    let (d, by) = match t.strip_suffix('K') {
        Some(d) => (d.to_string(), 1e3),
        None => (t, 1.0),
    };
    d.parse::<f64>().ok().map(|x| x * by)
}

#[test]
fn text_categories_scroll_where_desktop_scrolls_them() {
    // each chart of the corpus on its own page: about as many K… categories drawn as Desktop
    // showed before scrolling (lines too: they scroll past the least category width as columns
    // do), and the value axis topped by the label Desktop drew (every category read). Within one
    // category: BIcraft's plots are a few pixels wider than Desktop's (G227); the count at
    // Desktop's own plot lengths is `fluent_2_bands_show_every_category_that_fits_as_desktop_did`
    // (crates/render/src/axes.rs)
    let c = corpus();
    let cases = c["categorical"].as_array().unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", &json!({"name": "Overflow"}));
    let mut tables = Vec::new();
    for x in cases {
        let k = n(x, "categories");
        if !tables.contains(&k) {
            cats_table(&mut s, k);
            tables.push(k);
        }
    }
    run(&mut s, "report.new", &json!({}));
    let mut wrong = Vec::new();
    for (i, x) in cases.iter().enumerate() {
        let page = format!("P{i}");
        run(&mut s, "page.add", &json!({"display_name": page}));
        let t = format!("C{}", n(x, "categories"));
        run(
            &mut s,
            "visual.add",
            &json!({"page": page, "visual_type": x["type"], "x": 20, "y": 20,
                "width": x["width"], "height": x["height"],
                "fields": [{"role": "Category", "field": format!("{t}[K]")},
                           {"role": "Y", "field": format!("Sum({t}[Y])")}]}),
        );
        let r = run(
            &mut s,
            "report.render",
            &json!({"page": page, "text_dump": true, "system_fonts": false}),
        );
        let texts: Vec<String> = r["pages"][0]["texts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["t"].as_str().map(str::to_string))
            .collect();
        let shown = texts
            .iter()
            .filter(|t| t.len() == 5 && t.starts_with('K') && t[1..].bytes().all(|b| b.is_ascii_digit()))
            .count();
        let top = texts
            .iter()
            .filter_map(|t| label_number(t))
            .fold(f64::MIN, f64::max);
        let want_top = x["value_top"].as_f64().unwrap();
        if shown.abs_diff(n(x, "shown")) > 1 || shown >= n(x, "categories") || top != want_top {
            wrong.push(format!(
                "{} of {} categories, {} wide: {shown} shown (Desktop {}), value axis to {top} (Desktop {want_top})",
                x["type"],
                n(x, "categories"),
                x["width"],
                n(x, "shown"),
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The points table of the corpus' report: `N` 0 to `n` − 1, `Y1` (N mod 100, a spike and a dip),
/// `Y2` and `Y3`.
fn points_session(n: usize, legend: bool) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", &json!({"name": "Points"}));
    let (spike, dip) = (n * 3 / 5 + 37, n / 4 + 11);
    let m = if legend {
        format!(
            r#"let t = Table.FromColumns({{List.Numbers(0, {n})}}, {{"N"}}),
                s = Table.ExpandListColumn(Table.AddColumn(t, "S", each {{"a", "b", "c"}}), "S")
            in Table.AddColumn(s, "Y1", each if [N] = {spike} and [S] = "b" then 1000000 else Number.Mod([N], 100) + (if [S] = "a" then 0 else if [S] = "b" then 200 else 400))"#
        )
    } else {
        format!(
            r#"let t = Table.FromColumns({{List.Numbers(0, {n})}}, {{"N"}}),
                y1 = Table.AddColumn(t, "Y1", each if [N] = {spike} then 1000000 else if [N] = {dip} then -1000000 else Number.Mod([N], 100)),
                y2 = Table.AddColumn(y1, "Y2", each 300 + Number.Mod([N] * 7, 50))
            in Table.AddColumn(y2, "Y3", each 500 + Number.Mod([N], 13) * 3)"#
        )
    };
    let cols: &[(&str, &str)] = if legend {
        &[("N", "int64"), ("S", "string"), ("Y1", "int64")]
    } else {
        &[("N", "int64"), ("Y1", "int64"), ("Y2", "int64"), ("Y3", "int64")]
    };
    add_table(&mut s, "P", &m, cols);
    run(&mut s, "report.new", &json!({}));
    run(&mut s, "page.add", &json!({"display_name": "Main"}));
    s
}

fn line(s: &mut Session, fields: Value) -> String {
    let r = run(
        s,
        "visual.add",
        &json!({"page": "Main", "visual_type": "lineChart", "x": 0, "y": 0, "width": 400, "height": 300,
            "fields": fields}),
    );
    r["visual"].as_str().unwrap().to_string()
}

#[test]
fn a_continuous_line_keeps_about_as_many_points_as_desktop_drew() {
    // the bound counts a category once per legend series, not per value field: three value
    // fields keep about 3,500 categories, as one does; three legend series about 1,167 each
    let c = corpus();
    let cases: Vec<&Value> = c["continuous"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["axis"] == "number" && x.get("columns").is_none() && n(x, "categories") <= 20_000)
        .collect();
    assert!(cases.len() >= 3);
    for x in cases {
        let (cats, values, series) = (n(x, "categories"), n(x, "value_fields"), n(x, "legend_series"));
        let mut s = points_session(cats, series > 1);
        let mut f = vec![json!({"role": "Category", "field": "P[N]"})];
        if series > 1 {
            f.push(json!({"role": "Series", "field": "P[S]"}));
        }
        for k in 1..=values {
            f.push(json!({"role": "Y", "field": format!("Sum(P[Y{k}])")}));
        }
        let v = line(&mut s, Value::Array(f));
        let w = run(
            &mut s,
            "visual.rows",
            &json!({"page": "Main", "visual": v, "offset": 0}),
        );
        let d = &w["data"];
        assert_eq!(d["categories"]["sampled"], cats, "{}", d["categories"]);
        let kept = n(&d["categories"], "count");
        let want = n(x, "drawn");
        assert!(
            kept.abs_diff(want) * 10 <= want,
            "{values} value field(s), {series} series over {cats} categories: {kept} kept a line, Desktop drew {want}"
        );
        // the spike is kept, and the ends of the axis
        let ns: Vec<i64> = d["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r[0].as_i64())
            .collect();
        let last = i64::try_from(cats).unwrap() - 1;
        assert!(ns.contains(&0) && ns.contains(&last));
        let spike = i64::try_from(cats * 3 / 5 + 37).unwrap();
        assert!(ns.contains(&spike), "the spike at {spike} is lost");
    }
}
