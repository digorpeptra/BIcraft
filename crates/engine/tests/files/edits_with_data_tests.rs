//! A PBIX saved with edits holds the values the same model has once refreshed whole from its
//! sources (gap G479): random edits of a generated file (new rows, measures, calculated columns and
//! tables, relationships, functions, names exchanged, tables written again by a script), saved, and
//! each value compared with those of a full refresh of a copy, again after undoing and redoing each
//! edit past the saves. Before each save the session shows what the save writes. Other sequences put
//! a rename, a changed expression and new data in one save, over columns that call functions, date
//! hierarchies and the calculated tables that read them.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more sequences or others.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use bicraft_model::DataType;
use bicraft_pbix::structural::DataModelEditor;
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    s
}

fn editor(path: &Path) -> DataModelEditor<'static> {
    let pkg = bicraft_opc::Package::open(path).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    DataModelEditor::open(&part.data, &bicraft_pbix::DataModelLimits::default()).unwrap()
}

type Rows = BTreeMap<String, Vec<String>>;

fn shown(v: &CellValue) -> String {
    match v {
        // a sum may add its terms in another order
        CellValue::Real(x) => format!("{x:.9e}"),
        v => format!("{v:?}"),
    }
}

/// Every stored column of the file, by `table[column]`.
fn stored(path: &Path) -> Rows {
    let e = editor(path);
    let mut out = Rows::new();
    for t in &e.base().tables {
        for c in t.columns.iter().filter(|c| !c.is_row_number()) {
            let values = e.column_values(&t.name, &c.name).unwrap();
            out.insert(
                format!("{}[{}]", t.name, c.name),
                values.iter().map(shown).collect(),
            );
        }
    }
    out
}

/// What a full refresh of a copy of the file gives.
fn refreshed(path: &Path) -> Result<Rows, String> {
    let copy = path.with_file_name("refreshed.pbix");
    std::fs::copy(path, &copy).unwrap();
    let mut s = open(&copy);
    s.execute("model.refresh", &json!({"full": true, "backup": false}))
        .map_err(|e| format!("the refresh failed: {e}"))?;
    Ok(stored(&copy))
}

/// Each table as the session shows it.
fn answers(s: &mut Session) -> Vec<(String, Value)> {
    let names: Vec<String> = s
        .model
        .as_ref()
        .unwrap()
        .tables
        .iter()
        .map(|t| t.name.clone())
        .collect();
    let mut out: Vec<(String, Value)> = names
        .into_iter()
        .map(|t| {
            let query = format!("EVALUATE '{}'", t.replace('\'', "''"));
            let v = match s.execute("dax.evaluate", &json!({"query": query})) {
                Ok(v) => sorted_columns(&v),
                Err(e) => json!(e),
            };
            (t, v)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The rows of an answer; each names its columns, which a save may store in another order.
fn sorted_columns(v: &Value) -> Value {
    let rows = v.pointer("/results/0/rows").and_then(Value::as_array).unwrap();
    let mut out = Vec::new();
    for r in rows {
        let mut cells: Vec<(String, String)> = Vec::new();
        for (k, x) in r.as_object().unwrap() {
            let shown = x.as_f64().map_or_else(|| x.to_string(), |x| format!("{x:.9e}"));
            cells.push((k.clone(), shown));
        }
        cells.sort();
        out.push(cells);
    }
    json!(out)
}

fn difference(got: &Rows, want: &Rows) -> String {
    let mut out = String::new();
    for (k, w) in want {
        match got.get(k) {
            None => out.push_str(&format!("\n    {k}: missing")),
            Some(g) if g != w => out.push_str(&format!("\n    {k}: {g:?}\n      refreshed: {w:?}")),
            Some(_) => {}
        }
    }
    for k in got.keys().filter(|k| !want.contains_key(*k)) {
        out.push_str(&format!("\n    {k}: not after a refresh"));
    }
    out
}

fn warnings(out: &Value) -> Vec<&str> {
    let list = out["warnings"].as_array().into_iter().flatten();
    list.filter_map(Value::as_str).collect()
}

/// Saves the session; the file then holds what a full refresh gives, and what the session showed.
/// `false` when an expression has lost what it needs, which a refresh refuses too.
fn save_and_compare(s: &mut Session, path: &Path) -> Result<bool, String> {
    let broken = |e: &str| e.contains("needs a row context of a related table");
    let before = answers(s);
    match s.execute("file.save", &json!({"backup": false})) {
        Ok(_) => {}
        Err(e) if broken(&e) => return Ok(false),
        Err(e) => return Err(format!("not saved: {e}")),
    }
    let want = match refreshed(path) {
        Ok(rows) => rows,
        Err(e) if broken(&e) => return Ok(false),
        Err(e) => return Err(e),
    };
    let got = stored(path);
    if got != want {
        return Err(format!(
            "the saved values are not the refreshed ones{}",
            difference(&got, &want)
        ));
    }
    let after = answers(&mut open(path));
    for (b, a) in before.iter().zip(&after) {
        if b != a {
            return Err(format!("shown before the save: {b:?}\n    after: {a:?}"));
        }
    }
    Ok(true)
}

// ---- the generated file -----------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((x ^ (x >> 31)) % n as u64) as usize
    }

    fn one<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }
}

fn sales(r: &mut Rng) -> String {
    let mut csv = String::from("Id,Product,Qty,Day\n");
    for i in 0..4 + r.below(8) {
        csv.push_str(&format!(
            "{i},{},{},2024-0{}-0{}\n",
            // P9 matches no product
            r.one(&["P1", "P2", "P3", "P9"]),
            1 + r.below(9),
            1 + r.below(3),
            1 + r.below(9)
        ));
    }
    csv
}

fn products(r: &mut Rng) -> String {
    let mut csv = String::from("Code,Kind,Price\n");
    for p in ["P1", "P2", "P3", "P4"] {
        if p == "P1" || r.below(5) > 0 {
            csv.push_str(&format!(
                "{p},{},{}.5\n",
                r.one(&["K1", "K2", "K7"]),
                1 + r.below(30)
            ));
        }
    }
    csv
}

fn kinds(r: &mut Rng) -> String {
    let mut csv = String::from("Kind,Rate\n");
    for k in ["K1", "K2", "K3"] {
        if k == "K1" || r.below(4) > 0 {
            csv.push_str(&format!("{k},0.{}\n", 1 + r.below(9)));
        }
    }
    csv
}

const TOTALS: &[&str] = &[
    "SUM(Sales[Amount])",
    "SUMX(Sales, Sales[Qty])",
    "CALCULATE(SUM(Sales[Qty]), Product[Price] > 9)",
    "COUNTROWS(Sales) + 0",
];
const AMOUNTS: &[&str] = &[
    "Sales[Qty] * RELATED(Product[Price])",
    "Sales[Qty] * RELATED(Kind[Rate])",
    "Lib.Net(Sales[Qty], RELATED(Product[Price]))",
    "Sales[Qty] + 1",
];

/// Saves in `dir` a PBIX of three imported tables and what is computed from them.
fn build(dir: &Path, seed: u64) -> PathBuf {
    let mut r = Rng(seed);
    let mut s = Session::new();
    let mut step = |id: &str, p: Value| run(&mut s, id, p);
    step("model.new", json!({"name": "Shop"}));
    for (name, csv) in [
        ("Sales", sales(&mut r)),
        ("Product", products(&mut r)),
        ("Kind", kinds(&mut r)),
    ] {
        step("table.import", json!({"name": name, "csv": csv}));
    }
    step(
        "relationship.add",
        json!({"from": "Sales[Product]", "to": "Product[Code]", "name": "sales product"}),
    );
    step(
        "relationship.add",
        json!({"from": "Product[Kind]", "to": "Kind[Kind]", "name": "product kind"}),
    );
    step(
        "function.add",
        json!({"name": "Lib.Net", "expression": "(q: numeric, p) => q * p - COUNTROWS(Kind)"}),
    );
    let mut column = |table: &str, name: &str, ty: &str, e: &str| {
        step(
            "column.add",
            json!({"table": table, "name": name, "data_type": ty, "expression": e}),
        );
    };
    column("Sales", "Amount", "double", AMOUNTS[(seed % 4) as usize]);
    column("Product", "Sold", "int64", "CALCULATE(SUM(Sales[Qty]))");
    column(
        "Product",
        "Label",
        "string",
        "Product[Code] & \" \" & RELATED(Kind[Rate])",
    );
    step(
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": TOTALS[0]}),
    );
    let mut column = |table: &str, name: &str, ty: &str, e: &str| {
        step(
            "column.add",
            json!({"table": table, "name": name, "data_type": ty, "expression": e}),
        );
    };
    column("Kind", "Total of kind", "double", "[Total]");
    column("Kind", "Large", "boolean", "Kind[Total of kind] > 20");
    for (name, dax) in [
        // the blank row of the sales without a product
        ("Codes", "VALUES(Product[Code])"),
        ("Big", "FILTER(Sales, Sales[Amount] > 30)"),
        (
            "Summary",
            "ADDCOLUMNS(VALUES(Kind[Kind]), \"T\", [Total], \"Big ones\", CALCULATE(COUNTROWS(Sales)))",
        ),
        ("Days", "CALENDAR(MIN(Sales[Day]), MAX(Sales[Day]))"),
    ] {
        step("table.import", json!({"name": name, "dax": dax}));
    }
    step(
        "column.add",
        json!({"table": "Days", "name": "Sold that day", "data_type": "int64",
            "expression": "COUNTROWS(FILTER(Sales, Sales[Day] = Days[Date]))"}),
    );
    step(
        "table.import",
        json!({"name": "Twins", "csv": "Id,N\n1,5\n2,5\n3,6\n"}),
    );
    step(
        "table.import",
        json!({"name": "Loose", "csv": "N,Code\n5,P1\n7,P2\n6,P8\n"}),
    );
    // not read by anything that changes, but for the products
    step("table.import", json!({"name": "Apart", "csv": "N\n1\n2\n"}));
    step(
        "column.add",
        json!({"table": "Apart", "name": "Priced", "data_type": "double",
            "expression": "Apart[N] * MAX(Product[Price])"}),
    );
    step("report.new", json!({}));
    let path = dir.join("shop.pbix");
    step("file.save_as", json!({"path": path}));
    path
}

/// An edit drawn for the session; `None` when it does not apply to it.
fn edit(s: &mut Session, r: &mut Rng) -> Option<Edits> {
    let m = s.model.clone().unwrap();
    let has = |t: &str, c: &str| m.table(t).is_some_and(|t| t.columns.iter().any(|x| x.name == c));
    let set = |name: &str, csv: String| vec![("table.set_data", json!({"name": name, "csv": csv}))];
    Some(match r.below(16) {
        0 => set("Sales", sales(r)),
        1 => set("Product", products(r)),
        2 => set("Kind", kinds(r)),
        3 => vec![(
            "measure.set",
            json!({"name": "Total", "expression": r.one(TOTALS), "force": true}),
        )],
        4 if has("Sales", "Amount") => vec![(
            "column.set",
            json!({"table": "Sales", "name": "Amount", "expression": r.one(AMOUNTS), "force": true}),
        )],
        5 => vec![(
            "function.set",
            json!({"name": "Lib.Net", "expression": format!("(q: numeric, p) => q * p + {}", r.below(5))}),
        )],
        6 => vec![(
            "relationship.set",
            json!({"name": "sales product", "cross_filter":
                r.one(&["both", "single"])}),
        )],
        7 => {
            let active = m
                .relationships
                .iter()
                .find(|x| x.name == "product kind")?
                .is_active;
            vec![(
                "relationship.set",
                json!({"name": "product kind", "active": !active}),
            )]
        }
        8 => vec![(
            "partition.set",
            json!({"table": "Big", "expression": format!("FILTER(Sales, Sales[Amount] > {})", r.below(60))}),
        )],
        // two columns exchange their names
        9 if has("Sales", "Id") => vec![
            (
                "column.rename",
                json!({"table": "Sales", "name": "Id", "new_name": "tmp", "update_dax": true}),
            ),
            (
                "column.rename",
                json!({"table": "Sales", "name": "Qty", "new_name": "Id", "update_dax": true}),
            ),
            (
                "column.rename",
                json!({"table": "Sales", "name": "tmp", "new_name": "Qty", "update_dax": true}),
            ),
        ],
        10 => vec![(
            "table.rename",
            json!({"name": "Apart",
            "new_name": "Aside"}),
        )]
        .into_iter()
        .filter(|_| m.table("Apart").is_some())
        .collect(),
        // a table written again as it is by a script
        11 => {
            let name = r.one(&["Sales", "Product", "Kind"]);
            let out = s
                .execute(
                    "tmdl.script",
                    &json!({"objects": [{"kind": "table", "name": name}]}),
                )
                .ok()?;
            vec![("tmdl.apply", json!({"script": out["script"], "force": true}))]
        }
        12 => {
            let n = m.tables.iter().filter(|t| t.name.starts_with("Extra")).count();
            vec![(
                "table.import",
                json!({"name": format!("Extra {n}"), "dax": r.one(&[
                    "SELECTCOLUMNS(Kind, \"K\", Kind[Kind], \"L\", Kind[Large])",
                    "SUMMARIZE(Sales, Product[Kind], \"Q\", SUM(Sales[Qty]))",
                    "ROW(\"all\", [Total], \"codes\", COUNTROWS(Codes))",
                ])}),
            )]
        }
        13 => {
            let n = m.table("Kind")?.columns.len();
            vec![(
                "column.add",
                json!({"table": "Kind", "name": format!("More {n}"), "data_type": "double",
                    "expression": r.one(&["[Total] * 2", "COUNTROWS(Big)", "Kind[Rate] + 1"])}),
            )]
        }
        14 if has("Product", "Label") => vec![(
            "column.set",
            json!({"table": "Product", "name": "Code", "sort_by_column": "Sold", "force": true}),
        )],
        15 => vec![(
            "column.set",
            json!({"table": "Product", "name": "Price", "data_type": r.one(&["decimal", "double"]), "force": true}),
        )],
        _ => return None,
    })
}

/// [`build`] with automatic date hierarchies, one on a computed date, columns that call a function,
/// and calculated tables that read them.
fn build_dated(dir: &Path, seed: u64) -> PathBuf {
    let path = build(dir, seed);
    let mut s = open(&path);
    let mut step = |id: &str, p: Value| run(&mut s, id, p);
    // (its columns are those of the sales, whose names change below)
    step("table.remove", json!({"name": "Big", "force": true}));
    step("model.set", json!({"auto_date_time": true}));
    for (name, ty, e) in [
        ("Due", "dateTime", "Sales[Day] + 30"),
        ("Net", "double", "Lib.Net(Sales[Qty], RELATED(Product[Price]))"),
        ("Year due", "int64", "YEAR(Sales[Due])"),
        ("Late", "boolean", "Sales[Due].[MonthNo] > 3"),
    ] {
        step(
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty, "expression": e}),
        );
    }
    // (the hidden date tables have rows once saved)
    step("file.save", json!({"backup": false}));
    for (name, dax) in [
        (
            "Due years",
            "SELECTCOLUMNS(Sales, \"Y\", Sales[Year due], \"N\", Sales[Net], \"L\", Sales[Late])",
        ),
        (
            "In all",
            "ROW(\"net\", SUM(Sales[Net]), \"total\", [Total], \"last\", MAX(Sales[Due]))",
        ),
    ] {
        step("table.import", json!({"name": name, "dax": dax}));
    }
    step("file.save", json!({"backup": false}));
    path
}

/// A rename, a changed expression and new data, in any order, for one save of a [`build_dated`] file.
fn mixed(s: &mut Session, r: &mut Rng) -> Option<Edits> {
    let m = s.model.clone().unwrap();
    // by the first word of the name each had
    let sales = m.tables.iter().find(|t| t.name.starts_with("Sales"))?;
    let product = m.tables.iter().find(|t| t.name.starts_with("Product"))?;
    let named = |t: &bicraft_model::Table, name: &str| {
        let c = t.columns.iter().find(|c| c.name.starts_with(name)).unwrap();
        (t.name.clone(), c.name.clone())
    };
    let full = |t: &bicraft_model::Table, name: &str| {
        let (t, c) = named(t, name);
        format!("'{t}'[{c}]")
    };
    let new_name = |name: &str, r: &mut Rng| {
        let first = name.split(" v").next().unwrap_or(name);
        format!("{first} v{}", r.below(1000))
    };
    let rename = match r.below(9) {
        0 => (
            "table.rename",
            json!({"name": sales.name, "new_name": new_name(&sales.name, r)}),
        ),
        1 => (
            "table.rename",
            json!({"name": product.name, "new_name": new_name(&product.name, r)}),
        ),
        2 => {
            let total = m.tables.iter().flat_map(|t| &t.measures).next()?.name.clone();
            (
                "measure.rename",
                json!({"name": total, "new_name": new_name(&total, r)}),
            )
        }
        i => {
            let (t, c) = match i {
                3 => named(sales, "Day"),
                4 => named(sales, "Due"),
                5 => named(sales, "Net"),
                6 => named(sales, "Qty"),
                7 => named(sales, "Year due"),
                _ => named(product, "Price"),
            };
            (
                "column.rename",
                json!({"table": t, "name": c, "new_name": new_name(&c, r)}),
            )
        }
    };
    let (qty, price) = (full(sales, "Qty"), full(product, "Price"));
    let (day, due) = (full(sales, "Day"), full(sales, "Due"));
    let set = |name: &str, e: String| {
        let (table, name) = named(sales, name);
        (
            "column.set",
            json!({"table": table, "name": name, "expression": e, "force": true}),
        )
    };
    let expression = match r.below(6) {
        0 => set("Due", format!("{day} + {}", 1 + r.below(900))),
        1 => set(
            "Net",
            format!("Lib.Net({qty}, RELATED({price}) + {})", r.below(5)),
        ),
        2 => set("Year due", format!("YEAR({due}) + {}", r.below(5))),
        3 => set("Late", format!("{due}.[MonthNo] > {}", 1 + r.below(12))),
        4 => (
            "function.set",
            json!({"name": "Lib.Net", "expression": format!("(q: numeric, p) => q * p + {}", r.below(5))}),
        ),
        _ => (
            "partition.set",
            json!({"table": "In all", "expression":
                format!("ROW(\"net\", SUM({}) + {}, \"total\", 1, \"last\", MAX({due}))",
                    full(sales, "Net"), r.below(9))}),
        ),
    };
    // the files' headers are the names the columns have now
    let headed = |t: &bicraft_model::Table, csv: String, columns: &[&str]| {
        let (_, rows) = csv.split_once('\n').unwrap();
        let names: Vec<String> = columns.iter().map(|c| named(t, c).1).collect();
        format!("{}\n{rows}", names.join(","))
    };
    let data = match r.below(3) {
        0 => (
            "table.set_data",
            json!({"name": product.name, "csv": headed(product, products(r), &["Code", "Kind", "Price"])}),
        ),
        1 => ("table.set_data", json!({"name": "Kind", "csv": kinds(r)})),
        _ => (
            "table.set_data",
            json!({"name": sales.name, "csv": headed(sales, self::sales(r), &["Id", "Product", "Qty", "Day"])}),
        ),
    };
    // the expression uses the names of before the rename: it comes first
    Some(match r.below(3) {
        0 => vec![data, expression, rename],
        1 => vec![expression, data, rename],
        _ => vec![expression, rename],
    })
}

/// Opens a copy of a saved file and saves it again with one measure more: nothing else moves.
fn saved_again(path: &Path) -> Result<(), String> {
    let copy = path.with_file_name("again.pbix");
    std::fs::copy(path, &copy).unwrap();
    let mut s = open(&copy);
    run(
        &mut s,
        "measure.add",
        json!({"table": "Kind", "name": "One more", "expression": "1"}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    let (first, second) = (stored(path), stored(&copy));
    if first != second {
        return Err(format!("saved again{}", difference(&second, &first)));
    }
    Ok(())
}

type Edits = Vec<(&'static str, Value)>;

/// How the files of a sequence are made, and its edits.
#[derive(Clone, Copy)]
struct Kind {
    build: fn(&Path, u64) -> PathBuf,
    edit: fn(&mut Session, &mut Rng) -> Option<Edits>,
    /// Whether every edit must be done.
    strict: bool,
    /// Sequences run by default.
    cases: u64,
}

/// Runs the sequence `seed`; the edits it made and what failed.
fn sequence(dir: &Path, seed: u64, kind: Kind) -> Result<usize, String> {
    let path = (kind.build)(dir, seed);
    let mut r = Rng(seed ^ 0xED17);
    let mut s = open(&path);
    let mut log: Vec<String> = Vec::new();
    let fail = |log: &[String], e: String| format!("seed {seed}: {}\n  {e}", log.join("\n    then "));
    save_and_compare(&mut s, &path).map_err(|e| fail(&log, e))?;
    let mut states = vec![Some(stored(&path))];
    let mut steps = Vec::new();
    for _ in 0..4 {
        let Some(edits) = (kind.edit)(&mut s, &mut r).filter(|e| !e.is_empty()) else {
            continue;
        };
        let undo = |s: &mut Session| {
            run(s, "edit.history", json!({}))["undo"]
                .as_array()
                .unwrap()
                .len()
        };
        let before = undo(&mut s);
        for (id, p) in edits {
            let did = s.execute(id, &p).err();
            if let Some(e) = did.as_ref().filter(|_| kind.strict) {
                return Err(fail(&log, format!("{id} {p}: {e}")));
            }
            log.push(format!(
                "{id} {p}{}",
                did.map(|e| format!(" ({e})")).unwrap_or_default()
            ));
        }
        let made = undo(&mut s) - before;
        if made == 0 {
            continue;
        }
        let whole = save_and_compare(&mut s, &path).map_err(|e| fail(&log, e))?;
        saved_again(&path).map_err(|e| fail(&log, e))?;
        states.push(whole.then(|| stored(&path)));
        steps.push(made);
    }
    for (way, back) in [("undo", true), ("redo", false)] {
        for i in 0..steps.len() {
            let at = if back { steps.len() - 1 - i } else { i };
            for _ in 0..steps[at] {
                run(&mut s, &format!("edit.{way}"), json!({}));
            }
            log.push(format!("{way} of edit {at}"));
            let whole = save_and_compare(&mut s, &path).map_err(|e| fail(&log, e))?;
            let Some(want) = states[if back { at } else { at + 1 }].as_ref().filter(|_| whole) else {
                continue;
            };
            let got = stored(&path);
            if got != *want {
                return Err(fail(
                    &log,
                    format!("not the values it had{}", difference(&got, want)),
                ));
            }
        }
    }
    Ok(steps.len())
}

fn env_number(name: &str) -> Option<u64> {
    bicraft_env::var(name).ok()?.trim().parse().ok()
}

#[test]
fn saved_edits_hold_the_values_of_a_whole_refresh() {
    run_sequences(Kind {
        build,
        edit,
        strict: false,
        cases: 8,
    });
}

#[test]
fn a_rename_an_expression_and_new_data_in_one_save() {
    run_sequences(Kind {
        build: build_dated,
        edit: mixed,
        strict: true,
        cases: 4,
    });
}

fn run_sequences(kind: Kind) {
    let cases = env_number("BICRAFT_FUZZ_CASES").unwrap_or(kind.cases);
    let first = env_number("BICRAFT_FUZZ_SEED").unwrap_or(1);
    let next = std::sync::atomic::AtomicU64::new(0);
    let failures = std::sync::Mutex::new(Vec::new());
    let edits = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= cases {
                        break;
                    }
                    let dir = TempDir::new("edits-with-data");
                    match sequence(&dir, first + i, kind) {
                        Ok(n) => {
                            edits.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
                        }
                        Err(e) => failures.lock().unwrap().push(e),
                    }
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    assert!(
        failures.is_empty(),
        "{} of {cases} failed:\n{}",
        failures.len(),
        failures.iter().take(6).cloned().collect::<Vec<_>>().join("\n\n")
    );
    // the sequences did edit
    assert!(edits.into_inner() as u64 > cases);
}

// ---- one edit at a time -----------------------------------------------------------------------

fn session(dir: &TempDir) -> (Session, PathBuf) {
    let path = build(dir, 4);
    (open(&path), path)
}

/// The storage files of a table's column in the file, by path, both by the names they were made with.
fn files(path: &Path, table: &str, column: &str) -> Vec<(String, Vec<u8>)> {
    let pkg = bicraft_opc::Package::open(path).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    let (_, abf) =
        bicraft_pbix::read_data_model_keeping(&part.data, &bicraft_pbix::DataModelLimits::default()).unwrap();
    let abf = abf.unwrap();
    let abf = bicraft_abf::Abf::parse(&abf).unwrap();
    let mut out: Vec<(String, Vec<u8>)> = abf
        .files()
        .iter()
        .map(|f| f.path.clone())
        .filter(|f| f.contains(&format!("{table} (")) && f.contains(&format!("{column} (")))
        .map(|f| {
            let bytes = abf.read(&f).unwrap().to_vec();
            (f, bytes)
        })
        .collect();
    out.sort();
    out
}

/// New products: the sales' amounts, which read their prices, follow, with what reads the amounts;
/// the columns nothing moved keep their files.
#[test]
fn columns_that_read_new_rows_are_computed_again() {
    let dir = TempDir::new("edits-related");
    let (mut s, path) = session(&dir);
    let quantities = files(&path, "Sales", "Qty");
    assert!(!quantities.is_empty());
    let before = stored(&path);
    run(
        &mut s,
        "table.set_data",
        json!({"name": "Product", "csv": "Code,Kind,Price\nP1,K1,100.5\nP2,K1,200.5\nP3,K1,300.5\n"}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    let after = stored(&path);
    for changed in [
        "Sales[Amount]",
        "Kind[Total of kind]",
        "Summary[T]",
        "Apart[Priced]",
    ] {
        assert_ne!(before[changed], after[changed], "{changed}");
    }
    assert_eq!(quantities, files(&path, "Sales", "Qty"));
}

/// Calculated tables of as many rows as those encoded while others load, one with a calculated column of
/// its own, follow the rows they read; computed again to the values they have, they keep their files.
#[test]
fn a_large_calculated_table_is_compared_with_the_stored_one() {
    let dir = TempDir::new("edits-large-calculated");
    let path = dir.join("large.pbix");
    let rows = |of: &dyn Fn(u32) -> u32| -> String {
        let lines = (0..6_000u32).map(|i| format!("{i},{},{}\n", i % 7, of(i)));
        format!("Id,Kind,Amount\n{}", lines.collect::<String>())
    };
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Large"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Fact", "csv": rows(&|i| i % 900)}),
    );
    for name in ["Copy", "Alone"] {
        let of = "SELECTCOLUMNS(Fact, \"Id\", Fact[Id], \"Paid\", Fact[Amount])";
        let partition = json!({"source_type": "calculated", "expression": of});
        run(&mut s, "table.add", json!({"name": name, "partition": partition}));
    }
    run(&mut s, "file.save_as", json!({"path": path}));
    run(
        &mut s,
        "column.add",
        json!({"table": "Copy", "name": "Twice", "expression": "Copy[Paid] * 2"}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    let (before, paid) = (stored(&path), files(&path, "Copy", "Paid"));
    assert!(before["Copy[Paid]"].len() == 6_000 && !paid.is_empty());

    // (another kind: what the copy does not read)
    let same = rows(&|i| i % 900).replace(",3,", ",8,");
    run(&mut s, "table.set_data", json!({"name": "Fact", "csv": same}));
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    assert_ne!(before["Fact[Kind]"], stored(&path)["Fact[Kind]"]);
    assert_eq!(paid, files(&path, "Copy", "Paid"));

    let other = rows(&|i| i % 901);
    run(&mut s, "table.set_data", json!({"name": "Fact", "csv": other}));
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    let after = stored(&path);
    for changed in ["Copy[Paid]", "Copy[Twice]", "Alone[Paid]"] {
        assert_ne!(before[changed], after[changed], "{changed}");
    }
}

/// Two columns, then two tables, that exchange their names keep each its rows.
#[test]
fn names_are_exchanged() {
    let dir = TempDir::new("edits-exchange");
    let (mut s, path) = session(&dir);
    let before = stored(&path);
    let exchange = |s: &mut Session, id: &str, table: Option<&str>, a: &str, b: &str| {
        for (from, to) in [(a, "tmp"), (b, a), ("tmp", b)] {
            let mut p = json!({"name": from, "new_name": to});
            if let Some(t) = table {
                p["table"] = json!(t);
            }
            run(s, id, p);
        }
    };
    let quantities = files(&path, "Sales", "Qty");
    let rates = files(&path, "Kind", "Rate");
    assert!(!quantities.is_empty() && !rates.is_empty());
    exchange(&mut s, "column.rename", Some("Sales"), "Id", "Qty");
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    let after = stored(&path);
    assert_eq!(before["Sales[Id]"], after["Sales[Qty]"]);
    assert_eq!(before["Sales[Qty]"], after["Sales[Id]"]);
    assert_eq!(before["Sales[Amount]"], after["Sales[Amount]"]);
    exchange(&mut s, "table.rename", None, "Kind", "Apart");
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    let after = stored(&path);
    assert_eq!(before["Kind[Rate]"], after["Apart[Rate]"]);
    assert_eq!(before["Apart[N]"], after["Kind[N]"]);
    // renamed where they are stored, not read again from their source
    assert_eq!(quantities, files(&path, "Sales", "Qty"));
    assert_eq!(rates, files(&path, "Kind", "Rate"));
}

/// A table a TMDL script writes again without its lineage tags, a measure and a column added: its
/// rows are the ones it had.
#[test]
fn a_table_written_again_by_a_script_is_saved() {
    let dir = TempDir::new("edits-script");
    let (mut s, path) = session(&dir);
    let before = stored(&path);
    let script = run(
        &mut s,
        "tmdl.script",
        json!({"objects": [{"kind": "table", "name": "Kind"}]}),
    );
    let script: Vec<&str> = script["script"]
        .as_str()
        .unwrap()
        .lines()
        .filter(|l| !l.contains("lineageTag"))
        .collect();
    let script = script.join("\n").replace(
        "table Kind\n",
        "table Kind\n\n\t\tmeasure Kinds = COUNTROWS(Kind)\n\n\t\tcolumn Half = Kind[Rate] / 2\n\t\t\tdataType: double\n",
    );
    assert!(script.contains("Half"), "{script}");
    run(&mut s, "tmdl.apply", json!({"script": script}));
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    let after = stored(&path);
    assert_eq!(before["Kind[Rate]"], after["Kind[Rate]"]);
    assert_eq!(after["Kind[Half]"].len(), after["Kind[Rate]"].len());
}

/// A DirectQuery table is saved without rows, its query kept; what would read its rows is refused
/// by its name.
#[test]
fn a_direct_query_table_is_saved_without_rows() {
    const LIVE: &str = "let\n    Source = Sql.Database(\"srv.example.com\", \"shop\"),\n    T = Source{[Schema=\"dbo\", Item=\"Live\"]}[Data]\nin\n    T";
    let dir = TempDir::new("edits-direct");
    let (mut s, path) = session(&dir);
    let query = LIVE.replace('\n', "\n\t\t\t\t");
    let script = format!(
        "createOrReplace\n\n\ttable Live\n\t\tcolumn Id\n\t\t\tdataType: int64\n\t\t\tsourceColumn: Id\n\n\t\tcolumn \
         Amount\n\t\t\tdataType: double\n\t\t\tsourceColumn: Amount\n\n\t\tpartition Live = m\n\t\t\tmode: \
         directQuery\n\t\t\tsource =\n\t\t\t\t{query}\n"
    );
    run(&mut s, "tmdl.apply", json!({"script": script}));
    run(
        &mut s,
        "column.add",
        json!({"table": "Live", "name": "Twice", "data_type": "double", "expression": "Live[Amount] * 2"}),
    );
    let refused = |s: &mut Session| {
        run(
            s,
            "column.add",
            json!({"table": "Apart", "name": "Live rows", "data_type": "int64", "expression": "COUNTROWS(Live)"}),
        );
        let e = s.execute("file.save", &json!({"backup": false})).unwrap_err();
        assert!(e.contains("Live rows") && e.contains("DirectQuery"), "{e}");
    };
    refused(&mut s);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "file.save", json!({"backup": false}));
    let e = editor(&path);
    assert_eq!(e.row_count("Live").unwrap(), Some(0));
    let p = &e.base().table("Live").unwrap().partitions[0];
    assert_eq!(
        (p.mode.as_deref(), p.expression.as_deref()),
        (Some("directQuery"), Some(LIVE))
    );
    // a second save, over the stored table
    run(
        &mut s,
        "column.add",
        json!({"table": "Live", "name": "Note", "data_type": "string"}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    let saved = stored(&path);
    refused(&mut s);
    assert_eq!(saved, stored(&path));
    run(&mut s, "edit.undo", json!({}));
    // its query changed in the same save
    let script = run(
        &mut s,
        "tmdl.script",
        json!({"objects": [{"kind": "table", "name": "Live"}]}),
    );
    let script = script["script"].as_str().unwrap().replace("dbo", "sales");
    assert!(script.contains("sales"), "{script}");
    run(&mut s, "tmdl.apply", json!({"script": script}));
    refused(&mut s);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "file.save", json!({"backup": false}));
    // an imported table does not lose its rows to become one
    let script = run(
        &mut s,
        "tmdl.script",
        json!({"objects": [{"kind": "table", "name": "Loose"}]}),
    );
    let script = script["script"].as_str().unwrap();
    assert!(script.contains("mode: import"), "{script}");
    let script = script.replace("mode: import", "mode: directQuery");
    run(&mut s, "tmdl.apply", json!({"script": script}));
    let e = s.execute("file.save", &json!({"backup": false})).unwrap_err();
    assert!(
        e.contains("'Loose'") && e.contains("cannot become DirectQuery"),
        "{e}"
    );
    assert_eq!(stored(&path)["Loose[N]"].len(), 3);
}

/// A DirectQuery table of a PBIX stores no rows: its query, a query it reads and the server they name change, and
/// the save writes them. Where a table of stored rows reads the same, each is still refused.
#[test]
fn a_direct_query_table_of_a_pbix_takes_another_source() {
    let query = |item: &str| {
        format!(
            "let\n    Source = Sql.Database(Server, \"shop\"),\n    T = Source{{[Schema=\"dbo\", Item=\"{item}\"]}}[Data]\nin\n    T"
        )
    };
    let dir = TempDir::new("edits-direct-source");
    let (mut s, path) = session(&dir);
    run(
        &mut s,
        "expression.add",
        json!({"name": "Server", "expression": "\"dev.example.com\" meta [IsParameterQuery=true, Type=\"Text\"]"}),
    );
    let table = |s: &mut Session, name: &str, mode: &str| {
        let partition = json!({"source_type": "m", "expression": query(name)});
        run(s, "table.add", json!({"name": name, "partition": partition}));
        if mode != "import" {
            run(s, "table.set_storage_mode", json!({"table": name, "mode": mode}));
        }
        run(
            s,
            "column.add",
            json!({"table": name, "name": "Id", "data_type": "int64", "source_column": "Id"}),
        );
    };
    table(&mut s, "Live", "directQuery");
    run(&mut s, "file.save", json!({"backup": false}));
    let edits = [
        (
            "partition.set",
            json!({"table": "Live", "expression": query("Orders")}),
        ),
        (
            "sources.rebase",
            json!({"servers": {"dev.example.com": "prod.example.com"}}),
        ),
        ("expression.rename", json!({"name": "Server", "new_name": "Host"})),
        (
            "expression.set",
            json!({"name": "Host", "expression": "\"new.example.com\" meta [IsParameterQuery=true, Type=\"Text\"]"}),
        ),
    ];
    for (id, p) in &edits {
        let out = run(&mut s, id, p.clone());
        assert!(!out.to_string().contains("reloads the table"), "{id}: {out}");
    }
    run(&mut s, "file.save", json!({"backup": false}));
    let saved = open(&path);
    let m = saved.model.as_ref().unwrap();
    let live = m.table("Live").unwrap().partitions[0].expression.clone().unwrap();
    assert!(
        live.contains("Orders") && live.contains("Database(Host"),
        "{live}"
    );
    assert!(m.expressions[0].expression.contains("new.example.com"));
    assert_eq!(editor(&path).row_count("Live").unwrap(), Some(0));
    // the same source, read by a table that stores rows
    table(&mut s, "Kept", "import");
    for (id, p) in [
        (
            "partition.set",
            json!({"table": "Kept", "expression": query("Orders").replace("Server", "Host")}),
        ),
        (
            "partition.set",
            json!({"table": "Live", "mode": "import", "expression": query("Other").replace("Server", "Host")}),
        ),
    ] {
        let e = s.execute(id, &p).unwrap_err();
        assert!(e.contains("PBIP"), "{id} {p}: {e}");
    }
    run(
        &mut s,
        "partition.set",
        json!({"table": "Kept", "expression": "#table({\"Id\"}, {{Text.Length(Host)}})"}),
    );
    for (id, p) in [
        (
            "sources.rebase",
            json!({"servers": {"new.example.com": "prod.example.com"}}),
        ),
        ("expression.set", json!({"name": "Host", "expression": "\"x\""})),
    ] {
        let e = s.execute(id, &p).unwrap_err();
        assert!(
            e.contains("PBIP") || e.contains("nothing was changed"),
            "{id} {p}: {e}"
        );
    }
}

/// A file whose model takes another language is the file that language would have made: Swedish puts `Ö`
/// after `Z`, in the texts, in what is sorted by them and in the hierarchies over them, and writes a number in a
/// text its own way.
#[test]
fn another_language_orders_the_stored_texts_again() {
    let dir = TempDir::new("edits-language");
    let make = |name: &str, culture: &str| {
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Shop"}));
        run(&mut s, "model.set", json!({"culture": culture}));
        run(
            &mut s,
            "table.import",
            json!({"name": "Town", "csv": "Name,Code,Kind,People\nZorn,3,b,1.5\n\u{d6}rebro,1,a,2.5\nAlby,2,b,3.5\n"}),
        );
        run(
            &mut s,
            "table.import",
            json!({"name": "Visit", "csv": "Town,N\nAlby,1\n\u{d6}rebro,2\nZorn,3\nAlby,4\n"}),
        );
        run(
            &mut s,
            "column.set",
            json!({"table": "Town", "name": "Code", "sort_by_column": "Name"}),
        );
        run(
            &mut s,
            "column.add",
            json!({"table": "Town", "name": "Said", "data_type": "string", "expression": "FORMAT(Town[People], \"0.0\")"}),
        );
        run(
            &mut s,
            "relationship.add",
            json!({"from": "Visit[Town]", "to": "Town[Name]"}),
        );
        run(
            &mut s,
            "hierarchy.add",
            json!({"table": "Town", "name": "Towns", "levels": ["Kind", "Name"]}),
        );
        let path = dir.path().join(name);
        run(&mut s, "file.save_as", json!({"path": path}));
        path
    };
    let (path, want) = (make("en.pbix", "en-US"), make("sv.pbix", "sv-SE"));
    /// What the backup says of its languages, and the contents of its files but for its metadata, whatever
    /// their names.
    fn holds(path: &Path) -> (Vec<Option<u32>>, Vec<Vec<u8>>, String) {
        let pkg = bicraft_opc::Package::open(path).unwrap();
        let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
        let backup = bicraft_xpress9::decompress_datamodel(&part.data, 1 << 30).unwrap();
        let abf = bicraft_abf::Abf::parse(&backup).unwrap();
        let document = abf.database_entry().and_then(|f| abf.data(f)).unwrap();
        let mut said = vec![bicraft_abf::language(document)];
        let rows = bicraft_metadata::tables_from_sqlitedb_all(abf.metadata_sqlitedb().unwrap()).unwrap();
        for r in rows.rows("ColumnStorage") {
            if let Some(bicraft_metadata::MetaValue::Integer(l)) = r.get("Locale") {
                said.push(u32::try_from(*l).ok().filter(|l| *l != 0));
            }
        }
        said.sort_unstable();
        said.dedup();
        let mut files = Vec::new();
        let mut log = String::new();
        for f in abf.files() {
            let name = f.path.to_ascii_lowercase();
            if [".idf", ".idfmeta", ".dictionary", ".hidx"]
                .iter()
                .any(|e| name.ends_with(e))
            {
                files.push(abf.read(&f.path).unwrap().to_vec());
            } else if f.kind == bicraft_abf::FileKind::BackupLog {
                let text = abf.read(&f.path).unwrap().to_vec();
                log = text.iter().filter(|b| **b != 0).map(|b| char::from(*b)).collect();
            }
        }
        files.sort();
        let from = log.find("<Languages>").unwrap();
        let to = log.find("</Languages>").unwrap();
        (said, files, log[from..to].to_string())
    }
    let mut s = open(&path);
    run(&mut s, "model.set", json!({"culture": "sv-SE"}));
    let out = run(&mut s, "file.save", json!({"backup": false}));
    assert_eq!(warnings(&out), Vec::<&str>::new());
    let (got, want) = (holds(&path), holds(&want));
    assert_eq!(got.0, want.0, "the languages");
    assert_eq!(got.2, want.2, "the backup's own list of them");
    assert!(
        got.1 == want.1,
        "the stored columns, their orders and hierarchies"
    );
    assert_eq!(
        stored(&path)["Town[Said]"],
        ["1,5", "2,5", "3,5"].map(|t| format!("{:?}", CellValue::Text(t.into())))
    );
    // and again by the way back
    let mut s = open(&path);
    run(&mut s, "model.set", json!({"culture": "en-US"}));
    run(&mut s, "file.save", json!({"backup": false}));
    let (got, want) = (holds(&path), holds(&make("again.pbix", "en-US")));
    assert_eq!((got.0, got.2), (want.0, want.2));
    assert!(got.1 == want.1, "the stored columns, as first made");
}

/// A calculated column that can no longer be computed keeps its values, and the save says so.
#[test]
fn what_cannot_be_computed_again_is_named() {
    let dir = TempDir::new("edits-kept");
    let (mut s, path) = session(&dir);
    let before = stored(&path);
    run(
        &mut s,
        "relationship.set",
        json!({"name": "product kind", "active": false}),
    );
    let out = run(&mut s, "file.save", json!({"backup": false}));
    let said = warnings(&out);
    assert!(
        said.iter()
            .any(|w| w.contains("'Product'[Label]") && w.contains("keeps the values it had")),
        "{said:?}"
    );
    assert_eq!(before["Product[Label]"], stored(&path)["Product[Label]"]);
    run(
        &mut s,
        "relationship.set",
        json!({"name": "product kind", "active": true}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
}

/// A relationship and a hierarchy over columns not stored in the form they need, and a column
/// sorted by one whose values change: the columns are written again with their values.
#[test]
fn stored_columns_take_the_form_what_is_over_them_needs() {
    let dir = TempDir::new("edits-form");
    let (mut s, path) = session(&dir);
    let before = stored(&path);
    run(
        &mut s,
        "column.set",
        json!({"table": "Product", "name": "Kind", "is_available_in_mdx": false}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    run(
        &mut s,
        "column.set",
        json!({"table": "Product", "name": "Kind", "is_available_in_mdx": true}),
    );
    run(
        &mut s,
        "hierarchy.add",
        json!({"table": "Product", "name": "Kinds", "levels": ["Kind", "Code"]}),
    );
    // whole numbers a value encoding stores
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[Qty]", "to": "Apart[N]", "name": "sales apart"}),
    );
    run(
        &mut s,
        "column.set",
        json!({"table": "Product", "name": "Code", "sort_by_column": "Sold"}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    assert_eq!(before["Product[Kind]"], stored(&path)["Product[Kind]"]);
    // the first product sells the most: the last in the order of the codes
    run(
        &mut s,
        "table.set_data",
        json!({"name": "Sales", "csv": "Id,Product,Qty,Day\n0,P1,90,2024-01-01\n1,P2,2,2024-01-02\n"}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    let order = editor(&path).column_sort_order("Product", "Code").unwrap();
    assert_eq!(order.last(), Some(&CellValue::Text("P1".into())), "{order:?}");
}

/// A calculated column of a table of two partitions is written for each of them.
#[test]
fn a_column_of_two_partitions_is_written_in_both() {
    let dir = TempDir::new("edits-partitions");
    let (mut s, path) = session(&dir);
    let more = "#table(type table [N = Int64.Type], {{7}, {8}, {9}})";
    run(
        &mut s,
        "partition.add",
        json!({"table": "Apart", "name": "More", "expression": more}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    let before = stored(&path);
    run(
        &mut s,
        "table.set_data",
        json!({"name": "Product", "csv": "Code,Kind,Price\nP1,K1,1000.5\n"}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    let e = editor(&path);
    assert_eq!(e.partition_rows("Apart").unwrap(), Some(vec![2, 3]));
    assert_ne!(before["Apart[Priced]"], stored(&path)["Apart[Priced]"]);
    assert_eq!(before["Apart[N]"], stored(&path)["Apart[N]"]);
}

/// Values no computation gives twice come back when the edit that moved them is undone past its
/// save.
#[test]
fn undo_past_a_save_gives_the_very_values_back() {
    let dir = TempDir::new("edits-drawn");
    let (mut s, path) = session(&dir);
    run(
        &mut s,
        "column.add",
        json!({"table": "Kind", "name": "Drawn", "data_type": "double", "expression": "RAND() + [Total]"}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    let drawn = stored(&path)["Kind[Drawn]"].clone();
    run(
        &mut s,
        "measure.set",
        json!({"name": "Total", "expression": "1000", "force": true}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    assert_ne!(drawn, stored(&path)["Kind[Drawn]"]);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "file.save", json!({"backup": false}));
    assert_eq!(drawn, stored(&path)["Kind[Drawn]"]);
}

/// Adds a column `Read` to a table of a saved file (with a data type), or a table that has one
/// (without), makes the edits, saved one by one, and checks that the last moved it.
fn moved(name: &str, column: (&str, Option<&str>, &str), edits: &[(&str, Value)]) {
    let dir = TempDir::new(name);
    let (mut s, path) = session(&dir);
    let (table, ty, expression) = column;
    let (id, p) = match ty {
        Some(ty) => (
            "column.add",
            json!({"table": table, "name": "Read", "data_type": ty, "expression": expression}),
        ),
        None => ("table.import", json!({"name": table, "dax": expression})),
    };
    run(&mut s, id, p);
    let key = format!("{table}[Read]");
    let mut before = Vec::new();
    for (id, p) in edits {
        assert_eq!(save_and_compare(&mut s, &path), Ok(true), "{expression}");
        before = stored(&path)[&key].clone();
        run(&mut s, id, p.clone());
    }
    assert_eq!(save_and_compare(&mut s, &path), Ok(true), "{expression}");
    assert_ne!(before, stored(&path)[&key], "{expression}");
}

/// What a column reads without naming it: a table on the way of its filters, a function, the row
/// it is on, a table that is computed itself.
#[test]
fn columns_follow_what_they_read_without_naming_it() {
    let products = |csv: &str| ("table.set_data", json!({"name": "Product", "csv": csv}));
    // the products between the kinds and the sales, now all of one kind
    moved(
        "edits-between",
        (
            "Between",
            None,
            "ADDCOLUMNS(DISTINCT(Kind[Kind]), \"Read\", CALCULATE(SUM(Sales[Qty])))",
        ),
        &[products(
            "Code,Kind,Price\nP1,K1,1.5\nP2,K1,2.5\nP3,K1,3.5\nP4,K1,4.5\n",
        )],
    );
    moved(
        "edits-function",
        ("Sales", Some("double"), "Lib.Net(Sales[Qty], 2)"),
        &[(
            "function.set",
            json!({"name": "Lib.Net", "expression": "(q: numeric, p) => q * p + 7"}),
        )],
    );
    // a table computed again before what counts its rows
    moved(
        "edits-counted",
        ("Apart", Some("int64"), "COUNTROWS(Codes)"),
        &[products(
            "Code,Kind,Price\nP1,K1,1.5\nP5,K1,2.5\nP6,K1,2.5\nP7,K1,2.5\nP8,K1,2.5\n",
        )],
    );
    // the blank row of the sales whose product is not known
    moved(
        "edits-blank",
        ("Apart", Some("int64"), "COUNTROWS(VALUES(Product[Code]))"),
        &[
            products("Code,Kind,Price\nP1,K1,1.5\nP2,K1,2.5\nP3,K1,3.5\nP9,K1,4.5\n"),
            (
                "table.set_data",
                json!({"name": "Sales", "csv": "Id,Product,Qty,Day\n0,P0,2,2024-01-01\n"}),
            ),
        ],
    );
    // the filters of the row on the product, left when those on its own columns are taken off
    moved(
        "edits-left",
        (
            "Loose",
            Some("int64"),
            "CALCULATE(SUM(Loose[N]), REMOVEFILTERS(Loose[N]), REMOVEFILTERS(Loose[Code]))",
        ),
        &[
            products("Code,Kind,Price\nP1,K1,1.5\nP2,K1,2.5\n"),
            (
                "relationship.add",
                json!({"from": "Loose[Code]", "to": "Product[Code]", "name": "loose product"}),
            ),
            products("Code,Kind,Price\nP1,K1,1.5\n"),
        ],
    );
    // rows that are alike once the column that told them apart reads another one
    moved(
        "edits-alike",
        ("Twins", Some("int64"), "CALCULATE(SUM(Twins[N]))"),
        &[(
            "column.set",
            json!({"table": "Twins", "name": "Id", "source_column": "N"}),
        )],
    );
}

/// An expression that names what it reads by its new name has the values it had.
#[test]
fn a_rename_computes_nothing_again() {
    let dir = TempDir::new("edits-renamed");
    let (mut s, path) = session(&dir);
    run(
        &mut s,
        "column.add",
        json!({"table": "Kind", "name": "Drawn", "data_type": "double", "expression": "RAND() + Kind[Rate] + [Total]"}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    let before = stored(&path);
    run(
        &mut s,
        "column.rename",
        json!({"table": "Kind", "name": "Rate", "new_name": "New rate"}),
    );
    run(
        &mut s,
        "column.rename",
        json!({"table": "Kind", "name": "Total of kind", "new_name": "In all"}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    let after = stored(&path);
    assert_eq!(before["Kind[Drawn]"], after["Kind[Drawn]"]);
    assert_eq!(before["Kind[Total of kind]"], after["Kind[In all]"]);
    assert_eq!(before["Kind[Large]"], after["Kind[Large]"]);
    let e = editor(&path);
    let kind = e.base().table("Kind").unwrap();
    let drawn = kind.columns.iter().find(|c| c.name == "Drawn").unwrap();
    assert!(
        drawn.expression.as_deref().unwrap().contains("New rate"),
        "{drawn:?}"
    );
}

/// Nor does it a calculated table: it keeps its rows and its place, and follows whatever else changed in the same
/// save. One given another expression is computed.
#[test]
fn a_calculated_table_that_follows_a_rename_keeps_its_rows_and_its_place() {
    let dir = TempDir::new("edits-renamed-table");
    let (mut s, path) = session(&dir);
    run(
        &mut s,
        "table.import",
        json!({"name": "Draw", "dax": "SELECTCOLUMNS(Kind, \"K\", Kind[Kind], \"R\", RAND() + Kind[Rate])"}),
    );
    run(&mut s, "table.import", json!({"name": "Last", "csv": "A\n1\n"}));
    run(&mut s, "file.save", json!({"backup": false}));
    let order = |path: &Path| -> Vec<String> {
        let e = editor(path);
        e.base().tables.iter().map(|t| t.name.clone()).collect()
    };
    let (before, places) = (stored(&path), order(&path));
    let rename = |s: &mut Session, id: &str, p: Value| run(s, id, p);
    rename(
        &mut s,
        "column.rename",
        json!({"table": "Kind", "name": "Rate", "new_name": "Share"}),
    );
    rename(
        &mut s,
        "table.rename",
        json!({"name": "Kind", "new_name": "Sort"}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    let after = stored(&path);
    assert_eq!(before["Draw[R]"], after["Draw[R]"]);
    let renamed: Vec<String> = places.iter().map(|n| n.replace("Kind", "Sort")).collect();
    assert_eq!(order(&path), renamed);
    let e = editor(&path);
    let text = e.base().table("Draw").unwrap().partitions[0]
        .expression
        .clone()
        .unwrap();
    assert!(text.contains("Sort[Share]"), "{text}");
    drop(e);
    // a rename and new rows in one save: computed
    rename(
        &mut s,
        "column.rename",
        json!({"table": "Sort", "name": "Share", "new_name": "Part"}),
    );
    run(
        &mut s,
        "partition.set",
        json!({"table": "Draw", "expression":
            "SELECTCOLUMNS(Sort, \"K\", Sort[Kind], \"R\", RAND() + Sort[Part] + 1)"}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    assert_ne!(after["Draw[R]"], stored(&path)["Draw[R]"]);
}

/// The hidden date tables of the automatic date hierarchies follow the dates.
#[test]
fn automatic_date_tables_follow_the_dates() {
    let dir = TempDir::new("edits-auto-date");
    let (mut s, path) = session(&dir);
    run(&mut s, "model.set", json!({"auto_date_time": true}));
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    let of_dates = |rows: &Rows| -> usize {
        let hidden = rows.iter().filter(|(k, _)| k.starts_with("LocalDateTable"));
        hidden.map(|(_, v)| v.len()).sum()
    };
    let before = of_dates(&stored(&path));
    assert!(before > 0);
    run(
        &mut s,
        "table.set_data",
        json!({"name": "Sales", "csv": "Id,Product,Qty,Day\n0,P1,9,2020-01-01\n1,P2,2,2024-01-02\n"}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    assert!(of_dates(&stored(&path)) > before);
    // a computed date: of the same years, then of others
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Due", "data_type": "dateTime", "expression": "Sales[Day] + 1"}),
    );
    let due = s
        .model
        .as_ref()
        .unwrap()
        .table("Sales")
        .unwrap()
        .column("Due")
        .unwrap();
    assert!(!due.variations().is_empty());
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    for days in ["2", "700"] {
        let due = json!({"table": "Sales", "name": "Due", "expression": format!("Sales[Day] + {days}")});
        run(&mut s, "column.set", due);
        assert_eq!(save_and_compare(&mut s, &path), Ok(true), "{days}");
        let e = editor(&path);
        let due = e.base().table("Sales").unwrap().column("Due").unwrap().clone();
        assert_eq!(due.variations().len(), 1, "{days}");
        assert!(due.variations()[0].relationship.is_some(), "{days}");
    }
}

/// The hierarchy a date variation opens is written again with the values of its levels.
#[test]
fn the_hierarchy_of_a_variation_follows_its_levels() {
    let dir = TempDir::new("edits-variation");
    let (mut s, path) = session(&dir);
    let dates = "D,N\n2024-01-01,1\n2024-02-01,2\n2024-03-01,3\n";
    let level =
        json!({"table": "Dates", "name": "Level", "data_type": "double", "expression": "[Total] * Dates[N]"});
    for (id, p) in [
        ("table.import", json!({"name": "Dates", "csv": dates})),
        ("column.add", level),
        (
            "hierarchy.add",
            json!({"table": "Dates", "name": "By level", "levels": ["Level", "D"]}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Day]", "to": "Dates[D]", "name": "sales dates"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let of_day = bicraft_model::Variation {
        name: "Variation".into(),
        relationship: Some("sales dates".into()),
        default_hierarchy: Some(("Dates".into(), "By level".into())),
        is_default: true,
        ..Default::default()
    };
    let sales = s.model.as_mut().unwrap().table_mut("Sales").unwrap();
    sales
        .column_mut("Day")
        .unwrap()
        .set_variations(std::slice::from_ref(&of_day));
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    let before = stored(&path);
    run(
        &mut s,
        "measure.set",
        json!({"name": "Total", "expression": "1000", "force": true}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    assert_ne!(before["Dates[Level]"], stored(&path)["Dates[Level]"]);
    let e = editor(&path);
    let day = e.base().table("Sales").unwrap().column("Day").unwrap();
    assert_eq!(day.variations(), [of_day]);
}

/// Values no computation gives twice stay when only the names an expression reads change: a measure's,
/// and a column's whose name another table's column has too.
#[test]
fn a_renamed_measure_and_a_shared_column_name_compute_nothing_again() {
    let dir = TempDir::new("edits-renamed-measure");
    let (mut s, path) = session(&dir);
    for (table, name, e) in [
        ("Apart", "Rate", "Apart[N] * 2"),
        ("Kind", "Drawn", "RAND() + [Total] + Kind[Rate]"),
        ("Apart", "Drawn", "RAND() + [Total] + Apart[Rate]"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": table, "name": name, "data_type": "double", "expression": e}),
        );
    }
    run(&mut s, "file.save", json!({"backup": false}));
    let before = stored(&path);
    run(
        &mut s,
        "measure.rename",
        json!({"name": "Total", "new_name": "In all"}),
    );
    run(
        &mut s,
        "column.rename",
        json!({"table": "Kind", "name": "Rate", "new_name": "Share"}),
    );
    let shown = answers(&mut s);
    run(&mut s, "file.save", json!({"backup": false}));
    let after = stored(&path);
    for c in ["Kind[Drawn]", "Apart[Drawn]", "Apart[Rate]"] {
        assert_eq!(before[c], after[c], "{c}");
    }
    assert_eq!(shown, answers(&mut open(&path)));
}

/// A calculated table that can no longer be computed keeps its rows under the names its columns have
/// now, in the saved file and in one of another format, and both say so.
#[test]
fn a_renamed_table_that_cannot_be_computed_again_keeps_its_rows() {
    let dir = TempDir::new("edits-kept-table");
    let (mut s, path) = session(&dir);
    let rates = "SELECTCOLUMNS(Product, \"C\", Product[Code], \"R\", RELATED(Kind[Rate]))";
    run(&mut s, "table.import", json!({"name": "Rates", "dax": rates}));
    run(&mut s, "file.save", json!({"backup": false}));
    let before = stored(&path);
    let edit = |s: &mut Session| {
        run(
            s,
            "relationship.set",
            json!({"name": "product kind", "active": false}),
        );
        run(
            s,
            "column.rename",
            json!({"table": "Rates", "name": "R", "new_name": "Rate"}),
        );
    };
    edit(&mut s);
    let told = |out: &Value| {
        let said = warnings(out);
        for what in ["'Rates'", "'Product'[Label]"] {
            let named = |w: &&str| w.contains(what) && w.contains("keeps the values it had");
            assert!(said.iter().any(named), "{what}: {said:?}");
        }
    };
    let mut other = open(&path);
    edit(&mut other);
    told(&run(
        &mut other,
        "file.save_as",
        json!({"path": dir.join("P.pbip")}),
    ));
    told(&run(&mut s, "file.save", json!({"backup": false})));
    assert_eq!(before["Rates[R]"], stored(&path)["Rates[Rate]"]);
}

/// The columns of a table made from an expression name the columns they come from, as the engine writes
/// them, whether it is new or given again: a renamed one takes them along, and the file is saved.
#[test]
fn the_columns_of_an_imported_calculated_table_follow_a_rename() {
    let dir = TempDir::new("edits-inferred-names");
    let (mut s, path) = session(&dir);
    let dax = "SELECTCOLUMNS(Product, Product[Code], \"Twice\", Product[Code] & Product[Code])";
    for id in ["table.import", "table.set_data"] {
        run(&mut s, id, json!({"name": "Keys", "dax": dax}));
        let t = s.model.as_ref().unwrap().table("Keys").unwrap();
        let sources: Vec<_> = t.columns.iter().map(|c| c.source_column.as_deref()).collect();
        assert_eq!(sources, [Some("Product[Code]"), Some("[Twice]")], "{id}");
    }
    run(&mut s, "file.save", json!({"backup": false}));
    let of = |path: &Path| {
        stored(path)
            .into_iter()
            .filter(|(k, _)| k.starts_with("Keys["))
            .collect::<Vec<_>>()
    };
    let before = of(&path);
    run(
        &mut s,
        "column.rename",
        json!({"table": "Product", "name": "Code", "new_name": "Key"}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    let after = of(&path);
    let names: Vec<&str> = after.iter().map(|(k, _)| k.as_str()).collect();
    assert!(names.iter().any(|n| n.ends_with("Key]")), "{names:?}");
    let values = |rows: &[(String, Vec<String>)]| rows.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>();
    assert_eq!(values(&before), values(&after));
}

/// A calculated table with a calendar, that holds the default measure, is given its new rows.
#[test]
fn a_table_with_a_calendar_and_the_default_measure_takes_new_rows() {
    let dir = TempDir::new("edits-calendar");
    let (mut s, path) = session(&dir);
    run(
        &mut s,
        "measure.add",
        json!({"table": "Days", "name": "Count", "expression": "COUNTROWS(Days)"}),
    );
    let m = s.model.as_mut().unwrap();
    m.compatibility_level = Some(1702);
    m.extra.insert(
        "defaultMeasure".into(),
        json!({"table": "Days", "measure": "Count"}),
    );
    let groups = json!([{"timeUnit": "date", "primaryColumn": "Date"}]);
    m.table_mut("Days").unwrap().extra.insert(
        "calendars".into(),
        json!([{"name": "Cal", "calendarColumnGroups": groups}]),
    );
    s.dirty = true;
    run(&mut s, "file.save", json!({"backup": false}));
    let mut s = open(&path);
    let kept = |s: &Session| {
        let m = s.model.as_ref().unwrap();
        let days = m.table("Days").unwrap();
        (
            m.extra.get("defaultMeasure").cloned(),
            days.extra.get("calendars").cloned(),
        )
    };
    let before = kept(&s);
    assert!(before.0.is_some() && before.1.is_some());
    run(
        &mut s,
        "table.set_data",
        json!({"name": "Sales", "csv": "Id,Product,Qty,Day\n0,P1,9,2020-01-01\n1,P2,2,2020-01-05\n"}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    assert_eq!(stored(&path)["Days[Date]"].len(), 5);
    assert_eq!(kept(&open(&path)), before);
}

/// A column whose expression a rename rewrites is computed again when new rows, or a function it calls,
/// move its values in the same save; one that cannot be keeps them, under its new expression.
#[test]
fn a_renamed_expression_follows_what_else_changed() {
    let dir = TempDir::new("edits-renamed-stale");
    let (mut s, path) = session(&dir);
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Net", "data_type": "double",
            "expression": "Lib.Net(Sales[Qty], RELATED(Product[Price]))"}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    let rename = |s: &mut Session, name: &str, to: &str| {
        let p = json!({"table": "Product", "name": name, "new_name": to});
        run(s, "column.rename", p);
    };
    let before = stored(&path);
    rename(&mut s, "Price", "Cost");
    let function = json!({"name": "Lib.Net", "expression": "(q: numeric, p) => q * p + 70"});
    run(&mut s, "function.set", function);
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    let after = stored(&path);
    assert_ne!(before["Sales[Net]"], after["Sales[Net]"]);
    run(
        &mut s,
        "table.set_data",
        json!({"name": "Product", "csv": "Code,Kind,Cost\nP1,K1,100.5\nP2,K1,200.5\nP3,K1,300.5\n"}),
    );
    rename(&mut s, "Cost", "Price");
    assert_eq!(save_and_compare(&mut s, &path), Ok(true));
    assert_ne!(after["Sales[Net]"], stored(&path)["Sales[Net]"]);
    // Product[Label] reads the kinds' rates through the relationship
    let before = stored(&path);
    run(
        &mut s,
        "column.rename",
        json!({"table": "Kind", "name": "Rate", "new_name": "Share"}),
    );
    run(
        &mut s,
        "relationship.set",
        json!({"name": "product kind", "active": false}),
    );
    let out = run(&mut s, "file.save", json!({"backup": false}));
    assert!(
        warnings(&out).iter().any(|w| w.contains("'Product'[Label]")),
        "{out}"
    );
    assert_eq!(before["Product[Label]"], stored(&path)["Product[Label]"]);
    let e = editor(&path);
    let label = e.base().table("Product").unwrap().column("Label").unwrap();
    assert!(label.expression.as_deref().unwrap().contains("Share"));
}

/// Keys near one another and far apart (G652), a relationship drawn over them in the save that renames
/// one, changes a calculated column that reads through it and adds another: the file holds what a refresh
/// gives, then again once the other table has new keys, in a table of two partitions.
#[test]
fn relationships_over_keys_of_every_spread_are_saved_with_other_edits() {
    let spreads = [
        (1_i64, 40_i64),
        (100, -3_000),
        (20_011, 1_000),
        (17_000_003, 1_000),
        (34_000_001, -1_000_000_007),
    ];
    std::thread::scope(|scope| {
        for (step, first) in spreads {
            scope.spawn(move || drawn_over_keys(step, first));
        }
    });
}

fn drawn_over_keys(step: i64, first: i64) {
    let dir = TempDir::new("edits-spread");
    let (mut s, path) = session(&dir);
    let customers = |n: i64, by: i64| {
        let rows = (0..n).map(|i| format!("{},{}\n", first + i * step, i * by));
        format!("Key,Credit\n{}", rows.collect::<String>())
    };
    let orders = |from: i64, n: i64| {
        let rows = (from..from + n).map(|i| format!("{{{}, {}}}", first + (i * 7 % 60) * step, i % 5));
        let rows = rows.collect::<Vec<_>>().join(", ");
        format!("#table(type table [Key = Int64.Type, Qty = Int64.Type], {{{rows}}})")
    };
    run(
        &mut s,
        "table.import",
        json!({"name": "Customer", "csv": customers(50, 3)}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Orders", "m": orders(0, 90)}),
    );
    run(
        &mut s,
        "partition.add",
        json!({"table": "Orders", "name": "More", "expression": orders(90, 40)}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Orders", "name": "Due", "data_type": "int64", "expression": "Orders[Qty]"}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true), "{step}");
    let before = stored(&path);

    run(
        &mut s,
        "relationship.add",
        json!({"from": "Orders[Key]", "to": "Customer[Key]", "name": "orders customer"}),
    );
    run(
        &mut s,
        "column.rename",
        json!({"table": "Orders", "name": "Key", "new_name": "Client"}),
    );
    run(
        &mut s,
        "column.set",
        json!({"table": "Orders", "name": "Due",
                   "expression": "Orders[Qty] + RELATED(Customer[Credit])"}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Customer", "name": "Ordered", "data_type": "int64",
                   "expression": "CALCULATE(SUM(Orders[Qty]))"}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true), "{step}");
    let drawn = stored(&path);
    assert_eq!(before["Orders[Key]"], drawn["Orders[Client]"], "{step}");
    assert_ne!(before["Orders[Due]"], drawn["Orders[Due]"], "{step}");
    assert_eq!(
        editor(&path).partition_rows("Orders").unwrap(),
        Some(vec![90, 40])
    );

    run(
        &mut s,
        "table.set_data",
        json!({"name": "Customer", "csv": customers(60, 11)}),
    );
    assert_eq!(save_and_compare(&mut s, &path), Ok(true), "{step}");
    let after = stored(&path);
    assert_eq!(drawn["Orders[Client]"], after["Orders[Client]"], "{step}");
    assert_ne!(drawn["Orders[Due]"], after["Orders[Due]"], "{step}");
}

fn cells(s: &mut Session, query: &str) -> Value {
    run(s, "dax.evaluate", json!({"query": query}))["results"][0]["rows"].clone()
}

/// A column of a calculated table whose type is inferred takes the new type of the column it is, through the
/// tables made from one another, in one step to undo; one declared keeps its own (G479).
#[test]
fn a_column_of_a_calculated_table_follows_the_type_of_its_source() {
    for file in ["types.pbix", "types.pbip"] {
        let dir = TempDir::new("engine-inferred-types");
        let path = dir.join(file);
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "M"}));
        run(
            &mut s,
            "table.import",
            json!({"name": "T", "m": "#table(type table [k = text, x = text], {{\"a\", \"1\"}, {\"b\", \"20\"}})"}),
        );
        for (name, from) in [("T2", "T"), ("T3", "T2"), ("Kept", "T")] {
            // (a table is computed over the rows of a file)
            let made = dir.join("made.pbix");
            run(&mut s, "file.save_as", json!({"path": made, "overwrite": true}));
            let dax = format!("SELECTCOLUMNS({from}, \"x\", {from}[x])");
            run(&mut s, "table.import", json!({"name": name, "dax": dax}));
        }
        // a type somebody declared
        let kept = s
            .model
            .as_mut()
            .unwrap()
            .tables
            .iter_mut()
            .find(|t| t.name == "Kept");
        let kept = kept.unwrap().columns.iter_mut().find(|c| c.name == "x").unwrap();
        kept.extra.shift_remove("isDataTypeInferred");
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut s = open(&path);
        let types = |s: &Session| -> Vec<DataType> {
            let m = s.model.as_ref().unwrap();
            ["T", "T2", "T3", "Kept"]
                .iter()
                .map(|n| m.tables.iter().find(|t| t.name == *n).unwrap())
                .map(|t| t.columns.iter().find(|c| c.name == "x").unwrap().data_type)
                .collect()
        };
        let (text, whole) = (DataType::String, DataType::Int64);
        assert_eq!(types(&s), [text; 4], "{file}");
        run(
            &mut s,
            "column.set",
            json!({"table": "T", "name": "x", "data_type": "int64"}),
        );
        assert_eq!(types(&s), [whole, whole, whole, text], "{file}");
        let sums = "EVALUATE ROW(\"a\", SUM(T2[x]), \"b\", SUM(T3[x]))";
        assert_eq!(cells(&mut s, sums), json!([{"[a]": 21, "[b]": 21}]), "{file}");
        run(&mut s, "file.save", json!({"backup": false}));
        let mut again = open(&path);
        assert_eq!(types(&again), types(&s), "{file}");
        assert_eq!(cells(&mut again, sums), json!([{"[a]": 21, "[b]": 21}]), "{file}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(types(&s), [text; 4], "{file}");
    }
}

/// A rename of a column keeps the stored rows of the calculated tables over a calculated column that reads it, in
/// a project over its `cache.abf` as in a PBIX: computed again, one that BIcraft cannot evaluate would show none
/// (G672). `RAND` tells rows read from rows computed.
#[test]
fn a_rename_does_not_compute_calculated_tables_again() {
    for file in ["drawn.pbix", "drawn.pbip"] {
        let dir = TempDir::new("engine-rename-drawn");
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "M"}));
        run(
            &mut s,
            "table.import",
            json!({"name": "Sales", "m": "#table(type table [Gross = number], {{10}, {20}})"}),
        );
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": "Net", "data_type": "double", "expression": "Sales[Gross] * 0.5"}),
        );
        run(
            &mut s,
            "table.import",
            json!({"name": "Drawn", "dax": "ADDCOLUMNS(VALUES(Sales[Net]), \"r\", RAND())"}),
        );
        run(&mut s, "file.save_as", json!({"path": dir.join("drawn.pbix")}));
        let path = dir.join(file);
        if file.ends_with("pbip") {
            run(&mut s, "file.save_as", json!({"path": path}));
        }
        let mut s = open(&path);
        let drawn = "EVALUATE Drawn ORDER BY Drawn[Net]";
        let was = cells(&mut s, drawn);
        let renamed = |s: &mut Session| {
            run(
                s,
                "column.rename",
                json!({"table": "Sales", "name": "Gross", "new_name": "Total"}),
            );
            let m = s.model.as_ref().unwrap();
            let net = m.tables[0].columns.iter().find(|c| c.name == "Net").unwrap();
            assert!(net.expression.as_ref().unwrap().contains("Total"), "{net:?}");
        };
        renamed(&mut s);
        assert_eq!(cells(&mut s, drawn), was, "{file}");
        run(&mut s, "file.save", json!({"backup": false}));
        assert_eq!(cells(&mut open(&path), drawn), was, "{file}, saved");
        // another formula computes them again
        run(
            &mut s,
            "column.set",
            json!({"table": "Sales", "name": "Net", "expression": "Sales[Total] * 0.5 + 0"}),
        );
        assert_ne!(cells(&mut s, drawn), was, "{file}");
    }
}
