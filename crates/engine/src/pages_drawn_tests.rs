//! Pages drawn from a seed over any model, for [`super`]: tables, matrices, charts, cards and slicers of the
//! model's own columns, with measures of the forms people write, sorts, filters, conditional formats, data
//! bars, icons, sparklines, visual calculations, small multiples, items with no data, values shown as a
//! share, data formats and titles read from a measure.

use serde_json::{Value, json};

use super::Session;
use crate::both_engines::run;

pub struct Rng(pub u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    fn pick<T: Clone>(&mut self, l: &[T]) -> T {
        l[self.below(l.len())].clone()
    }
}

/// What the pages of a model are made of.
struct Parts {
    fact: String,
    /// Columns, as a field and as DAX, of the fact and of the tables it leads to.
    groups: Vec<(String, String)>,
    numbers: Vec<(String, String)>,
    /// Days of a table the fact leads to.
    days: Vec<(String, String)>,
    measures: Vec<String>,
}

fn parts(s: &Session) -> Option<Parts> {
    let snap = s.snapshot_with(&super::SnapshotLimits {
        data_budget_ms: 0,
        validate: false,
        ..super::SnapshotLimits::default()
    });
    let model = &snap["model"];
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let links: Vec<(String, String)> = list(&model["relationships"])
        .iter()
        .filter(|r| r["active"] == true)
        .map(|r| {
            let of = |k: &str| r[k].as_str().unwrap_or_default().to_string();
            (of("from_table"), of("to_table"))
        })
        .collect();
    let keys: Vec<(String, String)> = list(&model["relationships"])
        .iter()
        .map(|r| {
            let of = |k: &str| r[k].as_str().unwrap_or_default().to_string();
            (of("to_table"), of("to_column"))
        })
        .collect();
    let tables = list(&model["tables"]);
    // the fact: the table that leads to the most others, of those with a number
    let numbers = |t: &Value| -> Vec<Value> {
        let number = |c: &Value| matches!(c["data_type"].as_str(), Some("int64" | "double" | "decimal"));
        list(&t["columns"]).into_iter().filter(number).collect()
    };
    let leads = |t: &Value| {
        links
            .iter()
            .filter(|(from, _)| t["name"] == from.as_str())
            .count()
    };
    let mut facts: Vec<&Value> = tables.iter().filter(|t| !numbers(t).is_empty()).collect();
    facts.sort_by_key(|t| std::cmp::Reverse(leads(t)));
    let fact = facts.first()?["name"].as_str()?.to_string();
    let mut reached = vec![fact.clone()];
    for i in 0.. {
        let Some(from) = reached.get(i).cloned() else {
            break;
        };
        for (_, to) in links.iter().filter(|(f, _)| *f == from) {
            if !reached.contains(to) {
                reached.push(to.clone());
            }
        }
    }
    let mut made = Parts {
        fact: fact.clone(),
        groups: Vec::new(),
        numbers: Vec::new(),
        days: Vec::new(),
        measures: Vec::new(),
    };
    for t in &tables {
        let name = t["name"].as_str()?;
        made.measures.extend(
            list(&t["measures"])
                .iter()
                .filter_map(|m| m["name"].as_str().map(str::to_string)),
        );
        if !reached.iter().any(|r| r == name) {
            continue;
        }
        for c in list(&t["columns"]) {
            let Some(column) = c["name"].as_str() else {
                continue;
            };
            let both = (
                format!("{name}[{column}]"),
                format!("'{}'[{}]", name.replace('\'', "''"), column.replace(']', "]]")),
            );
            match c["data_type"].as_str() {
                Some("dateTime") if name != fact => {
                    // (a time function reads the days the facts lead to: G959)
                    if keys.iter().any(|k| k.0 == name && k.1 == column) {
                        made.days.push(both.clone());
                    }
                    made.groups.push(both);
                }
                Some("double" | "decimal") if name == fact => made.numbers.push(both),
                Some("int64") if name == fact => made.numbers.push(both),
                Some("string" | "int64" | "boolean") => made.groups.push(both),
                _ => {}
            }
        }
    }
    (!made.groups.is_empty() && !made.numbers.is_empty()).then_some(made)
}

/// A measure of a form people write.
fn measure(r: &mut Rng, p: &Parts) -> String {
    let n = r.pick(&p.numbers).1;
    let (g, h) = (r.pick(&p.groups).1, r.pick(&p.groups).1);
    let sum = match r.below(4) {
        0 if !p.measures.is_empty() => format!("[{}]", r.pick(&p.measures).replace(']', "]]")),
        1 => format!("AVERAGE({n})"),
        _ => format!("SUM({n})"),
    };
    let fact = format!("'{}'", p.fact.replace('\'', "''"));
    let of = |t: &str| t.split_once('[').map_or(t, |(t, _)| t).to_string();
    if !p.days.is_empty() && r.chance(35) {
        let d = r.pick(&p.days).1;
        return match r.below(8) {
            0 => format!("TOTALYTD({sum}, {d})"),
            1 => format!("CALCULATE({sum}, SAMEPERIODLASTYEAR({d}))"),
            2 => format!("CALCULATE({sum}, FILTER(ALLSELECTED({d}), {d} <= MAX({d})))"),
            3 => format!("AVERAGEX(DATESINPERIOD({d}, MAX({d}), -3, MONTH), {sum})"),
            4 => format!("CALCULATE({sum}, LASTNONBLANK({d}, {sum}))"),
            5 => format!("COUNTROWS(EXCEPT(VALUES({g}), CALCULATETABLE(VALUES({g}), PREVIOUSMONTH({d}))))"),
            6 => format!("VAR a = CALCULATE({sum}, DATEADD({d}, -1, QUARTER)) RETURN DIVIDE({sum} - a, a)"),
            _ => format!("CALCULATE(COUNTROWS({fact}), DATESBETWEEN({d}, BLANK(), MAX({d})))"),
        };
    }
    match r.below(22) {
        0 => sum,
        1 => format!("AVERAGEX(VALUES({g}), CALCULATE({sum}))"),
        2 => format!("DIVIDE({sum}, CALCULATE({sum}, ALLSELECTED({g})))"),
        3 => format!("DIVIDE({sum}, CALCULATE({sum}, ALL({})))", of(&g)),
        4 => format!("RANKX(ALLSELECTED({g}), CALCULATE({sum}))"),
        5 => format!("DISTINCTCOUNT({g})"),
        6 => format!("SUMX(TOPN(3, VALUES({g}), CALCULATE({sum})), CALCULATE({sum}))"),
        7 => format!("CONCATENATEX(TOPN(2, VALUES({g}), CALCULATE({sum}), DESC, {g}), {g}, \", \", {g})"),
        8 => format!("IF(HASONEVALUE({g}), SELECTEDVALUE({g}) & \"\", \"many \" & COUNTROWS(VALUES({g})))"),
        9 => format!(
            "VAR a = {sum} RETURN SWITCH(TRUE(), ISBLANK(a), BLANK(), a < 50, \"low\", a > 1000, \"high\", \"mid\")"
        ),
        10 => format!(
            "COUNTROWS(FILTER(VALUES({g}), CALCULATE({sum}) > AVERAGEX(ALLSELECTED({g}), CALCULATE({sum}))))"
        ),
        11 => format!("SUMX({fact}, {n} * {n})"),
        12 => format!("MEDIAN({n})"),
        13 => format!("PERCENTILEX.INC(VALUES({g}), CALCULATE({sum}), 0.9)"),
        14 => format!("STDEVX.P(VALUES({g}), CALCULATE({sum}))"),
        15 => format!("IF(ISINSCOPE({g}), {sum}, MAX({n}))"),
        16 => format!("IF({sum} > 100000, ERROR(\"too much\"), {sum})"),
        17 => format!("FORMAT({sum}, \"0.0\") & \" of \" & COUNTROWS(ALLSELECTED({g}))"),
        18 => format!("CALCULATE({sum}, KEEPFILTERS(TOPN(2, ALL({g}), CALCULATE({sum}))))"),
        19 => format!("VAR t = SUMMARIZE({fact}, {g}, {h}) RETURN COUNTROWS(t) + 0"),
        20 => format!("CALCULATE({sum}, REMOVEFILTERS({g}), VALUES({h}))"),
        _ => format!(
            "MAXX(ADDCOLUMNS(VALUES({g}), \"@a\", CALCULATE({sum})), [@a]) - MINX(VALUES({g}), CALCULATE({sum}))"
        ),
    }
}

const TYPES: &[(&str, &[&str], &str)] = &[
    ("tableEx", &["Values", "Values"], "Values"),
    ("tableEx", &["Values"], "Values"),
    ("pivotTable", &["Rows", "Rows", "Columns"], "Values"),
    ("pivotTable", &["Rows", "Columns"], "Values"),
    ("clusteredColumnChart", &["Category", "Series"], "Y"),
    ("barChart", &["Category", "Category"], "Y"),
    ("lineChart", &["Category", "Series"], "Y"),
    ("areaChart", &["Category"], "Y"),
    ("lineClusteredColumnComboChart", &["Category"], "Y"),
    ("pieChart", &["Category"], "Y"),
    ("treemap", &["Group"], "Values"),
    ("funnel", &["Category"], "Y"),
    ("waterfallChart", &["Category"], "Y"),
    ("ribbonChart", &["Category", "Series"], "Y"),
    ("scatterChart", &["Category"], "Y"),
    ("multiRowCard", &["Values"], "Values"),
    ("card", &[], "Values"),
    ("kpi", &["TrendLine"], "Indicator"),
    ("gauge", &[], "Y"),
    (
        "decompositionTreeVisual",
        &["ExplainBy", "ExplainBy", "ExplainBy"],
        "Analyze",
    ),
    ("keyDriversVisual", &["ExplainBy", "ExplainBy"], "Target"),
];

/// Adds `pages` pages to the report of `s`, and the measures they show; what the report refuses is left
/// out of both processes alike.
pub fn add(s: &mut Session, seed: u64, pages: usize) -> Result<(), String> {
    let r = &mut Rng(seed);
    let Some(p) = parts(s) else { return Ok(()) };
    let mut made: Vec<String> = Vec::new();
    for i in 0..pages * 6 {
        let name = format!("Drawn {i}");
        let mut m = json!({"table": p.fact, "name": name, "expression": measure(r, &p)});
        if r.chance(25) {
            let n = r.pick(&p.numbers).1;
            m["format_string_definition"] =
                json!(format!("IF(SUM({n}) > 500, \"#,0.0 \"\"big\"\"\", \"0.00\")"));
        } else if r.chance(50) {
            m["format_string"] = json!(r.pick(&["#,0.00", "0.0%", "#,0 €;(#,0 €);-", "Currency"]));
        }
        if run(s, "measure.add", &m).is_ok() {
            made.push(name);
        }
    }
    if s.report.is_none() {
        run(s, "report.new", &json!({}))?;
    }
    if made.is_empty() {
        return Err("no measure could be made".into());
    }
    for n in 0..pages {
        let page = run(
            s,
            "page.add",
            &json!({"display_name": format!("Drawn {n}"), "width": 3000, "height": 2000}),
        )?;
        let page = page["page"]
            .as_str()
            .or(page["name"].as_str())
            .unwrap_or_default()
            .to_string();
        let slicer = r.pick(&p.groups).0;
        let slicer = json!({"page": page, "visual_type": "slicer", "x": 0, "y": 0, "width": 400, "height": 400,
            "fields": [{"role": "Values", "field": slicer}]});
        let _ = run(s, "visual.add", &slicer);
        let button = json!({"page": page, "visual_type": "actionButton", "x": 500, "y": 0, "width": 200, "height": 80});
        if let Ok(b) = run(s, "visual.add", &button) {
            let kind = r.pick::<&str>(&["clear_all_slicers", "apply_all_slicers", "back"]);
            let action = json!({"page": page, "visual": b["visual"], "type": kind});
            let _ = run(s, "visual.set_action", &action);
        }
        for v in 0..5 {
            let place = (500 * (v % 3), 500 * (v / 3 + 1));
            let _ = visual(s, r, &p, &made, &page, place);
        }
    }
    Ok(())
}

fn visual(
    s: &mut Session,
    r: &mut Rng,
    p: &Parts,
    made: &[String],
    page: &str,
    (x, y): (usize, usize),
) -> Result<(), String> {
    let (kind, roles, value) = r.pick(TYPES);
    let mut fields: Vec<Value> = Vec::new();
    for role in roles {
        let of = r.pick(&p.groups).0;
        if !fields.iter().any(|f| f["field"] == of.as_str()) {
            fields.push(json!({"role": role, "field": of}));
        }
    }
    let first = fields.first().map(|f| f["field"].clone());
    let many = if matches!(
        kind,
        "tableEx" | "pivotTable" | "multiRowCard" | "lineClusteredColumnComboChart"
    ) {
        3
    } else {
        1
    };
    let mut values: Vec<String> = Vec::new();
    for _ in 0..=r.below(many) {
        let of = if r.chance(20) {
            let n = r.pick(&p.numbers).0;
            format!(
                "{}({n})",
                r.pick::<&str>(&["Sum", "Avg", "Min", "Max", "Count", "CountNonNull", "Median"])
            )
        } else {
            format!("[{}]", r.pick(made))
        };
        if !values.contains(&of) {
            values.push(of);
        }
    }
    for (i, v) in values.iter().enumerate() {
        let role = if i > 0 && kind == "lineClusteredColumnComboChart" {
            "Y2"
        } else {
            value
        };
        fields.push(json!({"role": role, "field": v}));
    }
    let v = run(
        s,
        "visual.add",
        &json!({"page": page, "visual_type": kind, "x": x, "y": y, "width": 480, "height": 480, "fields": fields}),
    )?;
    let v = v["visual"].as_str().unwrap_or_default().to_string();
    let with = |more: Value| -> Value {
        let mut p = json!({"page": page, "visual": v});
        for (k, x) in more.as_object().into_iter().flatten() {
            p[k] = x.clone();
        }
        p
    };
    let table = matches!(kind, "tableEx" | "pivotTable");
    let shown = r.pick(&values);
    let by = format!("[{}]", r.pick(made));
    let mut steps: Vec<(&str, Value)> = Vec::new();
    if r.chance(40) {
        let of = if r.chance(70) {
            json!(shown)
        } else {
            first.clone().unwrap_or(json!(shown))
        };
        steps.push((
            "visual.set_sort",
            with(json!({"field": of, "direction": r.pick::<&str>(&["asc", "desc"])})),
        ));
    }
    if let Some(first) = first.as_ref().filter(|_| r.chance(25)) {
        let top = json!({"field": first, "top": 1 + r.below(5), "by": by, "direction": r.pick::<&str>(&["top", "bottom"])});
        steps.push(("visual.filter", with(top)));
    }
    if r.chance(20) {
        steps.push((
            "visual.filter",
            with(json!({"field": shown, "op": r.pick::<&str>(&[">", "<=", "<>"]), "value": 10})),
        ));
    }
    if table {
        let rules = json!({"rules": {"field": by, "cases": [{"op": ">", "value": 100, "color": "#00AA00"},
            {"op": "<", "value": 10, "color": "#CC0000"}], "else": "#888888"}});
        let scale = json!({"gradient": {"field": by, "min": "#FFFFFF", "max": "#FF0000"}});
        let formats = [
            ("background", scale.clone()),
            ("font_color", rules),
            ("data_bars", json!({"data_bars": {}})),
            (
                "icon",
                json!({"icons": {"field": by, "preset": "traffic", "thresholds": [33, 67]}}),
            ),
        ];
        for (target, rule) in formats {
            if r.chance(35) {
                let to = r.pick::<&str>(&["values", "values_and_totals"]);
                let mut p = json!({"target": target, "series": shown, "rule": rule});
                if target != "data_bars" {
                    p["apply_to"] = json!(to);
                }
                steps.push(("visual.conditional", with(p)));
            }
        }
        if r.chance(25) {
            let calculation = r.pick::<&str>(&["RUNNINGSUM", "MOVINGAVERAGE", "PREVIOUS", "RANK"]);
            let name = shown.trim_matches(['[', ']']);
            let e = match calculation {
                "MOVINGAVERAGE" => format!("MOVINGAVERAGE([{name}], 2)"),
                "RANK" => format!("RANK(DENSE, ORDERBY([{name}], DESC))"),
                c => format!("{c}([{name}])"),
            };
            steps.push((
                "visual.calculation.add",
                with(json!({"name": "Calc", "expression": e})),
            ));
        }
        if r.chance(25) && !p.days.is_empty() {
            let line = json!({"y": by, "x": r.pick(&p.days).0});
            steps.push(("visual.add_sparkline", with(line)));
        }
        if r.chance(20) {
            let of = r.pick::<&str>(&[
                "percent_of_grand_total",
                "percent_of_column_total",
                "percent_of_row_total",
            ]);
            steps.push((
                "visual.show_value_as",
                with(json!({"role": "Values", "field": shown, "as": of})),
            ));
        }
    } else if r.chance(30) {
        let rule = json!({"gradient": {"field": by, "min": "#0000FF", "max": "#FFFF00"}});
        steps.push((
            "visual.conditional",
            with(json!({"target": "data_color", "rule": rule})),
        ));
    }
    if let Some(role) = roles.first().filter(|_| r.chance(15)) {
        steps.push((
            "visual.show_items_no_data",
            with(json!({"role": role, "show": true})),
        ));
    }
    if r.chance(15) && kind.ends_with("Chart") {
        steps.push((
            "visual.small_multiples",
            with(json!({"field": r.pick(&p.groups).0})),
        ));
    }
    if r.chance(20) {
        let title = json!({"target": "title_text", "rule": {"field_value": {"field": by, "as": "value"}}});
        steps.push(("visual.conditional", with(title)));
    }
    for (id, p) in steps {
        if let Err(e) = run(s, id, &p)
            && std::env::var_os("BICRAFT_BOTH_SHOW").is_some()
        {
            println!("left out: {e}");
        }
    }
    Ok(())
}
