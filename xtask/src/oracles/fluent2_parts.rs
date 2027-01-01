//! `oracle-gen fluentparts`: the parts of Desktop's new-report look still compared after
//! `fluent2` (G146) and the text order of an exported table (G53): line charts with each
//! `lineStyles.lineChartType`, tables, list slicers (multi select, single select, select all, a
//! selection) and a table sorted by a text column of mixed case, accents, digits, punctuation,
//! empty and blank values and non-Latin letters.
//! Role: create report (oracle)
//!
//! ```text
//! cargo xtask oracle-gen fluentparts DIR        -> DIR/cmds1.json, DIR/cmds2.json, DIR/layout.json
//! bicraft-cli run --file DIR/cmds1.json         -> DIR/proj/Parts.pbip
//! cargo xtask oracle-gen fluentparts DIR patch  -> the slicer selection written into the project
//! bicraft-cli run --file DIR/cmds2.json         -> DIR/parts.pbix
//! ```
//! Pages Lines, Tables, Slicers, Picked, Radio, Sort. What Desktop drew is in docs/dev/render.md ("Line shapes,
//! tables and slicers under Fluent 2"), what it exported in docs/formats/export-data.md ("Text order").

use std::path::Path;

use serde_json::{Value, json};

use super::{Cmds, fields, join, read_json, sorted_dirs, stable_name, write_json};

/// `Reg`: Group, Region, Value.
const REG: &str = "Group,Region,Value\nG1,A,40\nG1,B,60\nG1,C,100\nG2,D,80\nG2,E,20\n";

/// `Mon`: month names sorted by their number.
const MON: &str = "Month,MonthNo,Value\nJan,1,10\nFeb,2,30\nMar,3,20\nApr,4,50\nMay,5,40\nJun,6,60\n";

/// The words of the `Sort` page, in the order they are loaded (`None`: a blank).
pub const WORDS: &[Option<&str>] = &[
    Some("apple"),
    Some("Apple"),
    Some("APPLE"),
    Some("banana"),
    Some("b"),
    Some("B"),
    Some("a"),
    Some("z"),
    Some("Z"),
    Some("Zoe"),
    Some("zebra"),
    Some("zèbre"),
    Some("école"),
    Some("ecole"),
    Some("Ecole"),
    Some("éclair"),
    Some("Église"),
    Some("eglise"),
    Some("edge"),
    Some("10"),
    Some("9"),
    Some("2"),
    Some("2a"),
    Some("a2"),
    Some("100"),
    Some("1.5"),
    Some("-5"),
    Some("-Pedals"),
    Some("=Gloves"),
    Some("Pedals"),
    Some("Gloves"),
    Some("'quote"),
    Some("co-op"),
    Some("coop"),
    Some("cop"),
    Some("it's"),
    Some("its"),
    Some("_under"),
    Some("(paren)"),
    Some("#hash"),
    Some("#zeta"),
    Some("alpha"),
    Some("!bang"),
    Some("~tilde"),
    Some("@at"),
    Some("+plus"),
    Some("&and"),
    Some("$dollar"),
    Some("%pct"),
    Some("*star"),
    Some("/slash"),
    Some("[br"),
    Some("{cb"),
    Some("|pipe"),
    Some("^caret"),
    Some("`tick"),
    Some(".dot"),
    Some(",comma"),
    Some(";semi"),
    Some(":colon"),
    Some("?q"),
    Some("\"dq"),
    Some("<lt"),
    Some(">gt"),
    Some(" space"),
    Some(""),
    None,
    Some("Ωmega"),
    Some("ωmega"),
    Some("Ålborg"),
    Some("Ärger"),
    Some("Zürich"),
    Some("Øre"),
    Some("ß"),
    Some("strasse"),
    Some("straße"),
    Some("Œuf"),
    Some("oeuf"),
    Some("æble"),
    Some("ñandu"),
    Some("nandu"),
    Some("жук"),
    Some("Юг"),
    Some("日本"),
    Some("中文"),
    Some("한국"),
    Some("עברית"),
    Some("العربية"),
    Some("Ελλάδα"),
    Some("ไทย"),
];

/// The M expression of the `Words` table: each word with its position (1, 2, ...) as `N`.
fn words_m() -> String {
    let rows: Vec<String> = WORDS
        .iter()
        .zip(1..)
        .map(|(w, n)| match w {
            Some(w) => format!("{{\"{}\", {n}}}", w.replace('"', "\"\"")),
            None => format!("{{null, {n}}}"),
        })
        .collect();
    format!(
        "#table(type table [Word = nullable text, N = Int64.Type], {{{}}})",
        rows.join(", ")
    )
}

fn lit(v: &str) -> Value {
    json!({"expr": {"Literal": {"Value": v}}})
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

fn obj(object: &str, property: &str, value: &str) -> Value {
    json!({"object": object, "property": property, "value": lit(value)})
}

fn visuals() -> Vec<V> {
    let line = |key, ty: Option<&str>, at| V {
        page: "Lines",
        key,
        ty: "lineChart",
        at,
        fields: &[("Category", "Mon[Month]"), ("Y", "[MTotal]")],
        objects: ty
            .map(|t| vec![obj("lineStyles", "lineChartType", &format!("'{t}'"))])
            .unwrap_or_default(),
    };
    let slicer = |page, key, x, objects| V {
        page,
        key,
        ty: "slicer",
        at: (x, 20, 200, 240),
        fields: &[("Values", "Reg[Region]")],
        objects,
    };
    vec![
        line("line_default", None, (20, 20, 400, 280)),
        line("line_linear", Some("linear"), (440, 20, 400, 280)),
        line("line_smooth", Some("smooth"), (20, 320, 400, 280)),
        line("line_step", Some("step"), (440, 320, 400, 280)),
        V {
            page: "Tables",
            key: "table_two",
            ty: "tableEx",
            at: (20, 20, 400, 240),
            fields: &[("Values", "Reg[Region]"), ("Values", "[Total]")],
            objects: Vec::new(),
        },
        V {
            page: "Tables",
            key: "table_three",
            ty: "tableEx",
            at: (440, 20, 400, 240),
            fields: &[
                ("Values", "Reg[Group]"),
                ("Values", "Reg[Region]"),
                ("Values", "[Total]"),
            ],
            objects: Vec::new(),
        },
        V {
            page: "Tables",
            key: "table_months",
            ty: "tableEx",
            at: (860, 20, 300, 300),
            fields: &[("Values", "Mon[Month]"), ("Values", "[MTotal]")],
            objects: Vec::new(),
        },
        slicer("Slicers", "slicer_multi", 20, Vec::new()),
        slicer(
            "Slicers",
            "slicer_single",
            240,
            vec![obj("selection", "strictSingleSelect", "true")],
        ),
        slicer(
            "Slicers",
            "slicer_all",
            460,
            vec![obj("selection", "selectAllCheckboxEnabled", "true")],
        ),
        slicer("Picked", "slicer_picked", 20, Vec::new()),
        slicer(
            "Radio",
            "slicer_single_picked",
            20,
            vec![obj("selection", "strictSingleSelect", "true")],
        ),
        V {
            page: "Sort",
            key: "words",
            ty: "tableEx",
            at: (20, 20, 500, 680),
            fields: &[("Values", "Words[Word]"), ("Values", "[WN]")],
            objects: Vec::new(),
        },
    ]
}

/// The slicers given a selection by the patch step: page, key, selected regions (each alone on its
/// page, since slicers on one column filter each other).
const PICKED: &[(&str, &str, &[&str])] = &[
    ("Picked", "slicer_picked", &["B", "D"]),
    ("Radio", "slicer_single_picked", &["C"]),
];

/// `general.filter` selecting `vals` of `Reg[Region]`.
fn picked(vals: &[&str]) -> Value {
    let col = json!({"Column": {"Expression": {"SourceRef": {"Source": "r"}}, "Property": "Region"}});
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
    c.c("model.new", json!({"name": "Parts"}));
    for (name, csv, types) in [
        ("Reg", REG, json!({"Value": "double"})),
        ("Mon", MON, json!({"MonthNo": "int64", "Value": "double"})),
    ] {
        c.c("table.import", json!({"name": name, "csv": csv, "types": types}));
    }
    c.c("table.import", json!({"name": "Words", "m": words_m()}));
    c.c(
        "column.set",
        json!({"table": "Mon", "name": "Month", "sort_by_column": "MonthNo"}),
    );
    for (t, n, e) in [
        ("Reg", "Total", "SUM(Reg[Value])"),
        ("Mon", "MTotal", "SUM(Mon[Value])"),
        ("Words", "WN", "SUM(Words[N])"),
    ] {
        c.c(
            "measure.add",
            json!({"table": t, "name": n, "expression": e, "format_string": "0"}),
        );
    }
    // report.new names Desktop's new-report base theme without its file
    c.c("report.new", json!({}));
    // page 1 (Desktop's first page) stays empty; the others are keyed by their names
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
    c.c(
        "visual.set_sort",
        json!({"page": "Sort", "visual": visual_name("Sort", "words"), "field": "Words[Word]", "direction": "asc"}),
    );
    c.c(
        "project.new",
        json!({"dir": join(dir, &["proj"]), "name": "Parts"}),
    );
    write_json(&d.join("cmds1.json"), &c.value(), 1)?;
    let cmds2 = json!([
        {"command": "file.open", "params": {"path": join(dir, &["proj", "Parts.pbip"])}},
        {"command": "file.save_as", "params": {"path": join(dir, &["parts.pbix"]), "overwrite": true}}
    ]);
    write_json(&d.join("cmds2.json"), &cmds2, 1)?;
    write_json(&d.join("layout.json"), &Value::Array(layout), 1)?;
    println!("pages: {}", pages.join(","));
    Ok(())
}

/// Writes the [`PICKED`] slicers' `general.filter` into the project's visual files.
fn patch_selection(dir: &str) -> Result<(), String> {
    let pages = Path::new(dir)
        .join("proj")
        .join("Parts.Report")
        .join("definition")
        .join("pages");
    let mut done = 0usize;
    for p in sorted_dirs(&pages)? {
        // a page without visuals has no `visuals` folder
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
