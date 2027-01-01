//! `oracle-gen fluentchecks`: what was left to compare after `fluentparts` (G146, G53): the
//! subtitle and divider of a visual whose title is off, the line width, the Fluent 2 table's
//! Filter button and its count, the single-select slicer's automatic first item, and DAX text
//! comparisons (`<`, `=`, `MIN`, `MAX`, `TOPN`, `ORDER BY`) as queries for the engine.
//! Role: create report (oracle)
//!
//! ```text
//! cargo xtask oracle-gen fluentchecks DIR        -> DIR/cmds1.json, DIR/cmds2.json, DIR/layout.json,
//!                                                   DIR/queries.json
//! bicraft-cli run --file DIR/cmds1.json          -> DIR/proj/Checks.pbip
//! cargo xtask oracle-gen fluentchecks DIR patch  -> the slicer selection written into the project
//! bicraft-cli run --file DIR/cmds2.json          -> DIR/checks.pbix
//! ```
//! Pages Titles, Widths, Filters, Cross, PageF, Single, Radio. The queries run on the opened
//! report's engine (`oracles/interaction-oracle/replay.ps1 -Queries DIR/queries.json`). What Desktop
//! drew is in docs/dev/render.md ("Line shapes, tables and slicers under Fluent 2"), what its engine answered in
//! docs/formats/export-data.md ("Text order").

use std::path::Path;

use serde_json::{Value, json};

use super::fluent2_parts::WORDS;
use super::{Cmds, fields, join, read_json, sorted_dirs, stable_name, write_json};

/// `Reg`: Group, Region, Value.
const REG: &str = "Group,Region,Value\nG1,A,40\nG1,B,60\nG1,C,100\nG2,D,80\nG2,E,20\n";

/// `Mon`: month names sorted by their number.
const MON: &str = "Month,MonthNo,Value\nJan,1,10\nFeb,2,30\nMar,3,20\nApr,4,50\nMay,5,40\nJun,6,60\n";

/// Texts added to the export's words for the DAX comparisons: two accents on one letter, case
/// outside Latin, ligatures against their letters, punctuation inside a word.
pub const MORE_WORDS: &[&str] = &[
    "ee", "ée", "èe", "êe", "ëe", "eé", "eè", "resume", "résumé", "resumé", "rèsume", "Жук", "ЖУК", "αβγ",
    "ΑΒΓ", "ae", "ss", "oe", "Straße", "STRASSE", "a-b", "ab", "a'b", "a b", "A1", "a1", "Ǆ", "ǆ",
];

/// Every text of the DAX queries, in the order of their number `N` (`None`: a blank).
pub fn query_words() -> Vec<Option<&'static str>> {
    WORDS
        .iter()
        .copied()
        .chain(MORE_WORDS.iter().map(|w| Some(*w)))
        .collect()
}

/// A DAX string literal.
fn dax_str(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// The DAX table constructor of [`query_words`]: `{("apple", 1), ...}` (`Value1`, `Value2`).
fn words_table() -> String {
    let rows: Vec<String> = query_words()
        .iter()
        .zip(1..)
        .map(|(w, n)| match w {
            Some(w) => format!("({}, {n})", dax_str(w)),
            None => format!("(BLANK(), {n})"),
        })
        .collect();
    format!("{{{}}}", rows.join(", "))
}

/// Small sets whose `MINX`, `MAXX` and sorted concatenation show which spelling wins a tie.
const TIES: &[&[&str]] = &[
    &["école", "ecole", "Ecole"],
    &["apple", "Apple", "APPLE"],
    &["co-op", "coop"],
    &["ß", "ss", "strasse", "straße"],
    &["Œuf", "oeuf"],
    &["Ωmega", "ωmega"],
    &["10", "9", "2"],
    &["+plus", "~tilde", "_under"],
    &["", "a"],
    &["ée", "èe", "êe", "ëe", "ee"],
];

/// The queries: pairwise `<`, `=` and `==` over [`query_words`], `MIN`/`MAX` of the column and of
/// the constructor, the tie sets, `TOPN` and `ORDER BY`.
pub fn queries() -> Vec<String> {
    let t = words_table();
    let pairs = |cond: &str| {
        format!(
            "EVALUATE\nVAR T = {t}\nVAR A = SELECTCOLUMNS(T, \"A\", [Value1], \"NA\", [Value2])\n\
             VAR B = SELECTCOLUMNS(T, \"B\", [Value1], \"NB\", [Value2])\n\
             RETURN SELECTCOLUMNS(FILTER(CROSSJOIN(A, B), {cond}), \"NA\", [NA], \"NB\", [NB])"
        )
    };
    let mut q = vec![
        pairs("[A] < [B]"),
        pairs("[A] = [B] && [NA] <> [NB]"),
        pairs("[A] == [B] && [NA] <> [NB]"),
        format!(
            "EVALUATE\nVAR T = {t}\nRETURN ROW(\"min\", MINX(T, [Value1]), \"max\", MAXX(T, [Value1]), \
             \"colmin\", MIN(Words[Word]), \"colmax\", MAX(Words[Word]), \"distinct\", \
             COUNTROWS(DISTINCT(SELECTCOLUMNS(T, \"W\", [Value1]))))"
        ),
    ];
    for set in TIES {
        let s: Vec<String> = set.iter().map(|w| format!("({})", dax_str(w))).collect();
        let s = format!("{{{}}}", s.join(", "));
        q.push(format!(
            "EVALUATE ROW(\"min\", MINX({s}, [Value]), \"max\", MAXX({s}, [Value]), \"asc\", \
             CONCATENATEX({s}, [Value], \"|\", [Value], ASC), \"desc\", CONCATENATEX({s}, [Value], \
             \"|\", [Value], DESC))"
        ));
    }
    q.push(format!(
        "EVALUATE\nVAR T = {t}\nRETURN TOPN(5, T, [Value1], ASC)\nORDER BY [Value2]"
    ));
    q.push(format!(
        "EVALUATE\nVAR T = {t}\nRETURN TOPN(5, T, [Value1], DESC)\nORDER BY [Value2]"
    ));
    q.push(format!("EVALUATE {t}\nORDER BY [Value1], [Value2]"));
    q.push(format!("EVALUATE {t}\nORDER BY [Value1] DESC, [Value2]"));
    q.push("EVALUATE VALUES(Words[Word])\nORDER BY Words[Word]".into());
    q
}

fn lit(v: &str) -> Value {
    json!({"expr": {"Literal": {"Value": v}}})
}

fn obj(object: &str, property: &str, value: &str) -> Value {
    json!({"object": object, "property": property, "value": lit(value)})
}

/// One visual: page, key, type, (x, y, w, h), its fields, then `visual.format` objects.
struct V {
    page: &'static str,
    key: &'static str,
    ty: &'static str,
    at: (i64, i64, i64, i64),
    fields: &'static [(&'static str, &'static str)],
    objects: Vec<Value>,
}

const LINE: &[(&str, &str)] = &[("Category", "Mon[Month]"), ("Y", "[MTotal]")];
const TABLE: &[(&str, &str)] = &[("Values", "Reg[Region]"), ("Values", "[Total]")];

/// Title off (or on), the subtitle shown with `sub` as its text (empty: automatic), the divider.
fn header(title: bool, sub: &str) -> Vec<Value> {
    let mut o = vec![
        obj("title", "show", if title { "true" } else { "false" }),
        obj("subTitle", "show", "true"),
        obj("divider", "show", "true"),
    ];
    if !sub.is_empty() {
        o.push(obj("subTitle", "text", &format!("'{sub}'")));
    }
    o
}

fn visuals() -> Vec<V> {
    let v = |page, key, ty, at, fields, objects| V {
        page,
        key,
        ty,
        at,
        fields,
        objects,
    };
    let card: &[(&str, &str)] = &[("Values", "[Total]")];
    let width = |w: &str| vec![obj("lineStyles", "strokeWidth", &format!("{w}D"))];
    vec![
        v(
            "Titles",
            "line_off",
            "lineChart",
            (20, 20, 400, 200),
            LINE,
            header(false, "Sub line"),
        ),
        v(
            "Titles",
            "line_off_auto",
            "lineChart",
            (440, 20, 400, 200),
            LINE,
            header(false, ""),
        ),
        v(
            "Titles",
            "card_off",
            "card",
            (860, 20, 200, 140),
            card,
            header(false, "Sub card"),
        ),
        v(
            "Titles",
            "spark_off",
            "lineChart",
            (860, 180, 120, 50),
            LINE,
            header(false, "Sub spark"),
        ),
        v(
            "Titles",
            "spark_off_auto",
            "lineChart",
            (1000, 180, 120, 50),
            LINE,
            header(false, ""),
        ),
        v(
            "Titles",
            "line_on",
            "lineChart",
            (20, 260, 400, 200),
            LINE,
            header(true, "Sub on"),
        ),
        v(
            "Titles",
            "card_on",
            "card",
            (440, 260, 200, 140),
            card,
            header(true, "Sub card on"),
        ),
        v(
            "Titles",
            "spark_on",
            "lineChart",
            (660, 260, 120, 50),
            LINE,
            header(true, "Sub spark on"),
        ),
        v(
            "Widths",
            "w_one",
            "lineChart",
            (20, 20, 400, 280),
            LINE,
            Vec::new(),
        ),
        v(
            "Widths",
            "w_two",
            "lineChart",
            (440, 20, 400, 280),
            &[("Category", "Mon[Month]"), ("Y", "[MTotal]"), ("Y", "[MHalf]")],
            Vec::new(),
        ),
        v(
            "Widths",
            "w_4",
            "lineChart",
            (20, 320, 400, 280),
            LINE,
            width("4"),
        ),
        v(
            "Widths",
            "w_1",
            "lineChart",
            (440, 320, 400, 280),
            LINE,
            width("1"),
        ),
        v(
            "Widths",
            "w_linear",
            "lineChart",
            (860, 20, 400, 280),
            LINE,
            vec![obj("lineStyles", "lineChartType", "'linear'")],
        ),
        v("Filters", "tbl", "tableEx", (20, 20, 380, 220), TABLE, Vec::new()),
        v(
            "Filters",
            "tbl_title",
            "tableEx",
            (420, 20, 380, 220),
            TABLE,
            vec![
                obj("title", "show", "true"),
                obj("title", "text", "'Titled table'"),
            ],
        ),
        v(
            "Filters",
            "mtx",
            "pivotTable",
            (820, 20, 380, 220),
            &[("Rows", "Reg[Region]"), ("Values", "[Total]")],
            Vec::new(),
        ),
        v(
            "Filters",
            "mtx_title",
            "pivotTable",
            (20, 260, 380, 220),
            &[("Rows", "Reg[Region]"), ("Values", "[Total]")],
            vec![
                obj("title", "show", "true"),
                obj("title", "text", "'Titled matrix'"),
            ],
        ),
        v(
            "Filters",
            "tbl_vf1",
            "tableEx",
            (420, 260, 380, 220),
            TABLE,
            Vec::new(),
        ),
        v(
            "Filters",
            "tbl_vf2",
            "tableEx",
            (820, 260, 380, 220),
            TABLE,
            Vec::new(),
        ),
        v(
            "Cross",
            "cross_slicer",
            "slicer",
            (20, 20, 200, 200),
            &[("Values", "Reg[Group]")],
            Vec::new(),
        ),
        v(
            "Cross",
            "cross_cols",
            "clusteredColumnChart",
            (240, 20, 400, 260),
            &[("Category", "Reg[Region]"), ("Y", "[Total]")],
            Vec::new(),
        ),
        v(
            "Cross",
            "cross_tbl",
            "tableEx",
            (660, 20, 380, 260),
            TABLE,
            Vec::new(),
        ),
        v(
            "PageF",
            "pagef_tbl",
            "tableEx",
            (20, 20, 380, 260),
            TABLE,
            Vec::new(),
        ),
        v(
            "Single",
            "single",
            "slicer",
            (20, 20, 200, 240),
            &[("Values", "Reg[Region]")],
            vec![obj("selection", "strictSingleSelect", "true")],
        ),
        v(
            "Single",
            "single_tbl",
            "tableEx",
            (240, 20, 380, 260),
            TABLE,
            Vec::new(),
        ),
        v(
            "Single",
            "single_card",
            "card",
            (640, 20, 200, 120),
            card,
            Vec::new(),
        ),
        v(
            "Radio",
            "radio_group",
            "slicer",
            (20, 20, 200, 200),
            &[("Values", "Reg[Group]")],
            vec![obj("selection", "strictSingleSelect", "true")],
        ),
        v(
            "Radio",
            "radio_tbl",
            "tableEx",
            (240, 20, 380, 260),
            TABLE,
            Vec::new(),
        ),
    ]
}

/// The slicers given a selection by the patch step: page, key, selected groups.
const PICKED: &[(&str, &str, &[&str])] = &[("Cross", "cross_slicer", &["G1"])];

/// `general.filter` selecting `vals` of `Reg[Group]`.
fn picked(vals: &[&str]) -> Value {
    let col = json!({"Column": {"Expression": {"SourceRef": {"Source": "r"}}, "Property": "Group"}});
    let vals: Vec<Value> = vals
        .iter()
        .map(|v| json!([{"Literal": {"Value": format!("'{v}'")}}]))
        .collect();
    json!([{"properties": {"filter": {"filter": {"Version": 2,
        "From": [{"Name": "r", "Entity": "Reg", "Type": 0}],
        "Where": [{"Condition": {"In": {"Expressions": [col], "Values": vals}}}]}}}}])
}

pub fn run(dir: &str, patch: bool) -> Result<(), String> {
    if patch {
        return patch_selection(dir);
    }
    let d = Path::new(dir);
    std::fs::create_dir_all(d).map_err(|e| format!("{dir}: {e}"))?;
    let mut c = Cmds::default();
    c.c("model.new", json!({"name": "Checks"}));
    for (name, csv, types) in [
        ("Reg", REG, json!({"Value": "double"})),
        ("Mon", MON, json!({"MonthNo": "int64", "Value": "double"})),
    ] {
        c.c("table.import", json!({"name": name, "csv": csv, "types": types}));
    }
    let words: Vec<String> = WORDS
        .iter()
        .zip(1..)
        .map(|(w, n)| match w {
            Some(w) => format!("{{\"{}\", {n}}}", w.replace('"', "\"\"")),
            None => format!("{{null, {n}}}"),
        })
        .collect();
    c.c(
        "table.import",
        json!({"name": "Words", "m": format!(
            "#table(type table [Word = nullable text, N = Int64.Type], {{{}}})", words.join(", "))}),
    );
    c.c(
        "column.set",
        json!({"table": "Mon", "name": "Month", "sort_by_column": "MonthNo"}),
    );
    for (t, n, e) in [
        ("Reg", "Total", "SUM(Reg[Value])"),
        ("Mon", "MTotal", "SUM(Mon[Value])"),
        ("Mon", "MHalf", "SUM(Mon[Value]) / 2"),
    ] {
        c.c(
            "measure.add",
            json!({"table": t, "name": n, "expression": e, "format_string": "0"}),
        );
    }
    c.c("report.new", json!({}));
    c.c("page.rename", json!({"page": "Page 1", "display_name": "About"}));
    let vis = visuals();
    let mut pages: Vec<&str> = vec!["About"];
    let mut layout = Vec::new();
    for v in &vis {
        if !pages.contains(&v.page) {
            c.c(
                "page.add",
                json!({"display_name": v.page, "width": 1280, "height": 720, "key": v.page}),
            );
            pages.push(v.page);
        }
        let name = visual_name(v.page, v.key);
        let (x, y, w, h) = v.at;
        c.c(
            "visual.add",
            json!({"page": v.page, "visual_type": v.ty, "x": x, "y": y, "width": w, "height": h,
                   "fields": fields(v.fields), "key": v.key}),
        );
        if !v.objects.is_empty() {
            c.c(
                "visual.format",
                json!({"page": v.page, "visual": name, "objects": v.objects}),
            );
        }
        let page = pages.iter().position(|p| *p == v.page).unwrap_or(0);
        layout.push(
            json!({"page": page, "page_name": v.page, "key": v.key, "type": v.ty,
            "x": x, "y": y, "width": w, "height": h}),
        );
    }
    // visual-level filters: one field, then two fields
    // (and one on the titled matrix)
    c.c(
        "visual.filter",
        json!({"page": "Filters", "visual": visual_name("Filters", "mtx_title"),
               "field": "Reg[Region]", "in": ["A", "E"]}),
    );
    c.c(
        "visual.filter",
        json!({"page": "Filters", "visual": visual_name("Filters", "tbl_vf1"),
               "field": "Reg[Region]", "in": ["A", "B", "C"]}),
    );
    for (field, vals) in [
        ("Reg[Region]", json!(["A", "B", "D"])),
        ("Reg[Group]", json!(["G1"])),
    ] {
        c.c(
            "visual.filter",
            json!({"page": "Filters", "visual": visual_name("Filters", "tbl_vf2"),
                   "field": field, "in": vals}),
        );
    }
    c.c(
        "page.filter",
        json!({"page": "PageF", "field": "Reg[Group]", "in": ["G2"]}),
    );
    c.c(
        "project.new",
        json!({"dir": join(dir, &["proj"]), "name": "Checks"}),
    );
    write_json(&d.join("cmds1.json"), &c.value(), 1)?;
    let cmds2 = json!([
        {"command": "file.open", "params": {"path": join(dir, &["proj", "Checks.pbip"])}},
        {"command": "file.save_as", "params": {"path": join(dir, &["checks.pbix"]), "overwrite": true}}
    ]);
    write_json(&d.join("cmds2.json"), &cmds2, 1)?;
    write_json(&d.join("layout.json"), &Value::Array(layout), 1)?;
    let q: Vec<Value> = queries().into_iter().map(Value::String).collect();
    write_json(&d.join("queries.json"), &Value::Array(q), 1)?;
    println!("pages: {}", pages.join(","));
    Ok(())
}

/// Writes the [`PICKED`] slicers' `general.filter` into the project's visual files.
fn patch_selection(dir: &str) -> Result<(), String> {
    let pages = Path::new(dir)
        .join("proj")
        .join("Checks.Report")
        .join("definition")
        .join("pages");
    let mut done = 0usize;
    for p in sorted_dirs(&pages)? {
        if !p.join("visuals").is_dir() {
            continue;
        }
        for v in sorted_dirs(&p.join("visuals"))? {
            let f = v.join("visual.json");
            if !f.is_file() {
                continue;
            }
            let mut j = read_json(&f)?;
            let name = j.get("name").and_then(Value::as_str).unwrap_or_default();
            let Some((_, _, vals)) = PICKED.iter().find(|(p, k, _)| visual_name(p, k) == name) else {
                continue;
            };
            let Some(visual) = j.get_mut("visual").and_then(Value::as_object_mut) else {
                return Err(format!("{}: no `visual`", f.display()));
            };
            let objects = visual
                .entry("objects")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or_else(|| format!("{}: `objects` is not an object", f.display()))?;
            objects.insert("general".into(), picked(vals));
            write_json(&f, &j, 2)?;
            done += 1;
        }
    }
    if done != PICKED.len() {
        return Err(format!("patched {done} of {} slicers", PICKED.len()));
    }
    println!("patched {done} slicers");
    Ok(())
}

/// The name `visual.add` gives the visual keyed `key` on the page added with key `page`.
fn visual_name(page: &str, key: &str) -> String {
    stable_name(&format!("{}/{key}", stable_name(page)))
}
