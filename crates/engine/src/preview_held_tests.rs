//! How the store holds a table, whichever way its rows came (gap G904): as a load holds it, its codes compressed
//! and its values typed, in as few bytes.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};

use super::store::{ColData, Held};
use super::{Ctx, PreviewLimits, filters};
use crate::Session;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A column as the store has it.
pub(crate) fn column(s: &Session, table: &str, column: &str) -> Arc<ColData> {
    let mut st = s.preview.acquire(s);
    let limits = PreviewLimits {
        rows_per_visual: 0,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: usize::MAX,
        fallback_rows: usize::MAX,
        budget: std::time::Duration::from_secs(60),
        now: filters::clock(s),
        utc_offset: filters::utc_offset(s),
    };
    let model = s.model.as_ref().unwrap();
    let mut ctx = Ctx {
        s,
        st: &mut st,
        model,
        limits: &limits,
    };
    ctx.column(table, column)
        .unwrap_or_else(|e| panic!("{table}[{column}]: {e:?}"))
}

/// Whether the codes are compressed, how the values are held, and the bytes of both.
pub(crate) fn held(c: &ColData) -> (bool, &'static str, usize) {
    let values = match c.values.held() {
        Held::Numbers(_) => "numbers",
        Held::Texts(_) => "texts",
        Held::Cells => "one by one",
    };
    (
        c.codes.as_packed().is_some(),
        values,
        super::memory::base_bytes(c),
    )
}

/// Every type of column, of few and of many values, with and without blanks; what each expression of a row `_` is.
const COLUMNS: [(&str, &str, &str); 15] = [
    ("Key", "Int64.Type", "_"),
    (
        "Quantity",
        "Int64.Type",
        "if Number.Mod(_, 7) = 0 then null else Number.Mod(_ * 13, 9)",
    ),
    ("Far", "Int64.Type", "Number.Mod(_ * 7919, 100003) * 1000003"),
    ("Price", "Currency.Type", "Number.Mod(_ * 31, 401) / 4"),
    ("Huge", "Currency.Type", "90000000000000 + _"),
    ("Rate", "type number", "Number.Mod(_ * 37, 211) / 8"),
    (
        "Signed",
        "type number",
        "if _ = 5 then -0.0 else if _ = 6 then 0.0 else _ / 3",
    ),
    ("Name", "type text", "\"Customer \" & Text.From(_)"),
    (
        "City",
        "type text",
        "if Number.Mod(_, 5) = 0 then null else \"City \" & Text.From(Number.Mod(_, 11))",
    ),
    (
        "Day",
        "type date",
        "Date.AddDays(#date(2020, 1, 1), Number.Mod(_ * 3, 300))",
    ),
    (
        "Moment",
        "type datetime",
        "#datetime(2020, 1, 1, 0, 0, 0) + #duration(0, 0, _, 0)",
    ),
    ("Truth", "type logical", "Number.Mod(_, 3) = 0"),
    ("Nothing", "type text", "null"),
    ("One", "type text", "\"same\""),
    ("Sorted", "Int64.Type", "Number.IntegerDivide(_, 100)"),
];

fn query() -> String {
    let types: Vec<String> = COLUMNS.iter().map(|(n, t, _)| format!("{n} = {t}")).collect();
    let values: Vec<&str> = COLUMNS.iter().map(|(_, _, e)| *e).collect();
    format!(
        "#table(type table [{}], List.Transform({{1..400}}, each {{{}}}))",
        types.join(", "),
        values.join(", ")
    )
}

type Forms = BTreeMap<&'static str, (bool, &'static str, usize)>;

fn forms(s: &Session, table: &str) -> Forms {
    let all = COLUMNS.iter().map(|(n, _, _)| (*n, held(&column(s, table, n))));
    all.collect()
}

/// `got` is held as `want`, a loaded table, and takes no more room.
fn same(way: &str, got: &Forms, want: &Forms) {
    for (name, (packed, values, bytes)) in want {
        let (p, v, b) = got[name];
        assert_eq!((p, v), (*packed, *values), "{way}: [{name}]");
        // (a buffer of texts may have grown past them)
        assert!(
            b <= bytes + bytes / 10,
            "{way}: [{name}] takes {b} bytes, {bytes} loaded"
        );
    }
}

fn rows(s: &mut Session, table: &str) -> Value {
    run(
        s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE {table} ORDER BY {table}[Key]"), "max_rows": 1000}),
    )["results"][0]["rows"]
        .clone()
}

/// A new session on the project, that keeps its tables in `dir`.
fn open(dir: &TempDir, file: &str) -> Session {
    let mut s = Session::new();
    s.set_kept_folder(dir.join("cache"));
    s.kept_tables.always = true;
    run(&mut s, "file.open", json!({"path": dir.join(file)}));
    s
}

/// The project's files without the rows it keeps.
fn without_rows(dir: &std::path::Path) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.file_name().is_some_and(|n| n == ".pbi") {
            std::fs::remove_dir_all(&p).unwrap();
        } else if p.is_dir() {
            without_rows(&p);
        }
    }
}

#[test]
fn a_table_is_held_as_a_load_holds_it_whichever_way_it_comes() {
    let dir = TempDir::new("held");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(&mut s, "table.import", json!({"name": "T", "m": query()}));
    run(&mut s, "file.save_as", json!({"path": dir.join("p/Shop.pbip")}));
    without_rows(&dir.join("p"));
    drop(s);

    let mut first = open(&dir, "p/Shop.pbip");
    let loaded = forms(&first, "T");
    let values = rows(&mut first, "T");
    // what a load gives: compressed all, and typed the many
    assert!(loaded.values().all(|(packed, _, _)| *packed), "{loaded:?}");
    assert_eq!(loaded["Name"].1, "texts");
    for many in ["Key", "Far", "Price", "Rate", "Day", "Moment", "Huge", "Signed"] {
        assert_eq!(loaded[many].1, "numbers", "[{many}]");
    }
    // writing the table leaves it as it is
    first.kept_tables.finish();
    let unpacked = |s: &Session| {
        COLUMNS
            .iter()
            .any(|(n, _, _)| column(s, "T", n).codes.col_packed().is_none())
    };
    assert!(!unpacked(&first));

    let mut second = open(&dir, "p/Shop.pbip");
    let ran = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = Arc::clone(&ran);
    second.set_loading(move |_| {
        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    same("read back", &forms(&second, "T"), &loaded);
    assert_eq!(rows(&mut second, "T"), values);
    assert_eq!(
        ran.load(std::sync::atomic::Ordering::Relaxed),
        0,
        "read back, not loaded"
    );

    // a change of the model and its undo, which read the tables again
    run(
        &mut second,
        "column.add",
        json!({"table": "T", "name": "Twice", "expression": "T[Key] * 2"}),
    );
    let (packed, kind, _) = held(&column(&second, "T", "Twice"));
    assert_eq!((packed, kind), (true, "numbers"), "a calculated column");
    run(&mut second, "edit.undo", json!({}));
    same("after an undo", &forms(&second, "T"), &loaded);

    // a table computed from it
    run(
        &mut second,
        "table.import",
        json!({"name": "C", "dax": "FILTER(T, TRUE())"}),
    );
    same("a computed table", &forms(&second, "C"), &loaded);
    assert_eq!(
        rows(&mut second, "C").to_string().replace("C[", "T["),
        values.to_string()
    );
    run(&mut second, "edit.undo", json!({}));

    // the rows of a refresh, kept in the project
    run(&mut second, "model.refresh", json!({}));
    drop(second);
    let mut refreshed = open(&dir, "p/Shop.pbip");
    assert!(dir.join("p/Shop.SemanticModel/.pbi/bicraft-data.bin").is_file());
    same("a refreshed project", &forms(&refreshed, "T"), &loaded);
    assert_eq!(rows(&mut refreshed, "T"), values);

    // a PBIX: its values stay as its file has them
    run(
        &mut refreshed,
        "file.save_as",
        json!({"path": dir.join("Shop.pbix")}),
    );
    let mut pbix = open(&dir, "Shop.pbix");
    let ids = |c: &ColData| c.codes.as_packed().unwrap().lut().len() * 4;
    for (name, _, _) in COLUMNS {
        let c = column(&pbix, "T", name);
        let (packed, _, bytes) = held(&c);
        assert!(packed, "a PBIX: [{name}]");
        // (the file's own numbers of its values may lie apart: their table is as long as their range)
        let most = loaded[name].2 * 11 / 10;
        assert!(
            bytes - ids(&c) <= most,
            "a PBIX: [{name}] takes {bytes} bytes, {most} at most"
        );
    }
    assert_eq!(rows(&mut pbix, "T"), values);
}
