//! The rows an open file shows after each command that changes them (newest_rows.rs, gap G706): the same
//! edits on a project with Desktop's `cache.abf`, on the same project without data and on a PBIX must
//! answer alike, in the session, after an undo, after a save and once opened again.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::Session;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    s
}

fn rows_of(qty: &[(i64, i64)]) -> String {
    let rows: Vec<String> = qty.iter().map(|(k, n)| format!("{{{k}, {n}}}")).collect();
    format!(
        "let Source = #table(type table [Key = Int64.Type, Qty = Int64.Type], {{{}}}) in Source",
        rows.join(", ")
    )
}

/// The kinds of file, and the file of each: a project with a cache, one without, a PBIX.
const KINDS: [&str; 3] = ["cached", "plain", "pbix"];

fn files(dir: &TempDir) -> [PathBuf; 3] {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "m": rows_of(&[(1, 10), (2, 20)])}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Goals", "m": rows_of(&[(1, 5), (2, 6)])}),
    );
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Entered", "columns": ["k", {"name": "v", "type": "whole"}], "rows": [["a", 1], ["b", 2]]}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Twice", "data_type": "int64", "expression": "Sales[Qty] * 2"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Total", "dax": "ROW(\"sum\", SUM(Sales[Qty]) + SUM(Entered[v]))"}),
    );
    let pbix = dir.join("Shop.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix}));
    let cached = dir.join("cached/Shop.pbip");
    run(&mut open(&pbix), "file.save_as", json!({"path": cached}));
    assert!(dir.join("cached/Shop.SemanticModel/.pbi/cache.abf").is_file());
    let plain = dir.join("plain/Shop.pbip");
    run(
        &mut open(&pbix),
        "file.save_as",
        json!({"path": plain, "cache": false}),
    );
    [cached, plain, pbix]
}

/// What the file shows: each query's rows, or its error.
fn shown(s: &mut Session, queries: &[&str]) -> Vec<Value> {
    let one = |q: &&str| match s.execute("dax.evaluate", &json!({"query": q})) {
        Ok(v) => v["results"][0]["rows"].clone(),
        Err(e) => json!(e),
    };
    queries.iter().map(one).collect()
}

/// Runs `edits` on each kind of file; after each, after an undo and a redo of the last, after a save and
/// once opened again, all three answer `queries` as the project without data does, whose rows can only
/// come from its definition.
fn alike(name: &str, edits: &[(&str, Value)], queries: &[&str]) {
    let dir = TempDir::new("engine-newest-rows");
    let files = files(&dir);
    let mut open_files = files.each_ref().map(|p| open(p));
    let mut said = vec!["opened".to_string()];
    let check = |all: &mut [Session; 3], at: &str| {
        let [cached, plain, pbix] = all.each_mut().map(|s| shown(s, queries));
        for (kind, got) in [(KINDS[0], cached), (KINDS[2], pbix)] {
            assert_eq!(got, plain, "{name}, {at}: {kind}");
        }
        plain
    };
    let first = check(&mut open_files, "opened");
    let mut last = first.clone();
    for (id, p) in edits {
        for s in &mut open_files {
            run(s, id, p.clone());
        }
        said.push(format!("{id} {p}"));
        let before = std::mem::replace(&mut last, check(&mut open_files, &said.join(", ")));
        for s in &mut open_files {
            run(s, "edit.undo", json!({}));
        }
        let undone = check(&mut open_files, &format!("{} undone", said.join(", ")));
        assert_eq!(undone, before, "{name}: {id} undone");
        for s in &mut open_files {
            run(s, "edit.redo", json!({}));
        }
        check(&mut open_files, &format!("{} redone", said.join(", ")));
    }
    assert_ne!(first, last, "{name}: the edits change nothing that is asked");
    for s in &mut open_files {
        run(s, "file.save", json!({}));
    }
    assert_eq!(check(&mut open_files, "saved"), last, "{name}");
    let mut open_files = files.each_ref().map(|p| open(p));
    assert_eq!(check(&mut open_files, "opened again"), last, "{name}");
    // a PBIX of the project
    let to = dir.join("Out.pbix");
    run(&mut open_files[0], "file.save_as", json!({"path": to}));
    assert_eq!(shown(&mut open(&to), queries), last, "{name}: the PBIX saved");
}

const SALES: &str =
    "EVALUATE SELECTCOLUMNS(Sales, \"k\", Sales[Key], \"q\", Sales[Qty], \"t\", Sales[Twice]) ORDER BY [k]";
const TOTAL: &str = "EVALUATE Total";
const GROUPED: &str = "EVALUATE SUMMARIZECOLUMNS(Sales[Key], \"q\", SUM(Sales[Qty])) ORDER BY Sales[Key]";

fn every_path() {
    alike(
        "import with replace",
        &[(
            "table.import",
            json!({"name": "Sales", "replace": true, "m": rows_of(&[(1, 100), (3, 300), (4, 400)])}),
        )],
        &[SALES, TOTAL, GROUPED, "EVALUATE Goals"],
    );
    alike(
        "rows typed in",
        &[(
            "table.enter_data",
            json!({"name": "Entered", "replace": true, "columns": ["k", {"name": "v", "type": "whole"}],
                   "rows": [["a", 7], ["c", 8], ["d", 9]]}),
        )],
        &["EVALUATE Entered ORDER BY Entered[k]", TOTAL],
    );
    alike(
        "an edited query, by hand and by Close & Apply",
        &[
            (
                "partition.set",
                json!({"table": "Sales", "expression": rows_of(&[(5, 50)])}),
            ),
            (
                "query.apply",
                json!({"queries": [{"name": "Sales", "expression": rows_of(&[(6, 60), (7, 70)])}]}),
            ),
        ],
        &[SALES, TOTAL, GROUPED],
    );
    alike(
        "renamed columns and tables, then new rows",
        &[
            (
                "column.rename",
                json!({"table": "Sales", "name": "Qty", "new_name": "Pieces"}),
            ),
            ("table.rename", json!({"name": "Sales", "new_name": "Orders"})),
            (
                "table.import",
                json!({"name": "Orders", "replace": true, "m": rows_of(&[(9, 90)])
                    .replace("Qty", "Pieces")}),
            ),
        ],
        &[
            "EVALUATE SUMMARIZECOLUMNS(\"n\", COUNTROWS(Goals), \"s\", SUM(Total[sum]))",
            "EVALUATE Orders",
        ],
    );
    alike(
        "calculated columns and tables of another formula",
        &[
            (
                "column.set",
                json!({"table": "Sales", "name": "Twice", "expression": "Sales[Qty] * 3"}),
            ),
            (
                "partition.set",
                json!({"table": "Total", "expression": "ROW(\"sum\", SUM(Sales[Twice]))"}),
            ),
        ],
        &[SALES, TOTAL],
    );
}

#[test]
fn every_kind_of_file_shows_the_rows_of_its_last_edit() {
    every_path();
}

#[test]
fn every_kind_of_file_shows_the_rows_of_its_last_edit_by_blocks() {
    crate::preview::by_blocks(every_path);
}

/// A redacted copy of a project whose table was given other rows since Desktop's cache has those rows, and
/// the former ones are nowhere in it.
#[test]
fn a_redacted_copy_has_the_rows_of_the_last_edit() {
    let dir = TempDir::new("engine-newest-rows-redacted");
    let [cached, ..] = files(&dir);
    let mut s = open(&cached);
    let rows = json!({"name": "Sales", "replace": true, "m": rows_of(&[(1, 100), (3, 300), (4, 400)])});
    run(&mut s, "table.import", rows);
    run(&mut s, "file.save", json!({}));
    let copy = dir.join("copy/Shop.pbip");
    run(
        &mut Session::new(),
        "file.redact",
        json!({"path": cached, "out": copy}),
    );
    assert_eq!(shown(&mut open(&copy), &[SALES]), shown(&mut s, &[SALES]));
    let cache = dir.join("copy/Shop.SemanticModel/.pbi/cache.abf");
    if let Ok(bytes) = std::fs::read(cache) {
        let limits = bicraft_pbix::DataModelLimits::default();
        let held = bicraft_pbix::structural::DataModelEditor::open(&bytes, &limits).unwrap();
        assert_ne!(held.row_count("Sales").unwrap(), Some(2), "the former rows");
    }
}

/// `allow_cache_abf: false` reads the rows of the last refresh and the queries, never the backup.
#[test]
fn a_backup_not_allowed_is_not_read() {
    let dir = TempDir::new("engine-newest-rows-not-allowed");
    let [cached, ..] = files(&dir);
    let mut s = open(&cached);
    let ask = |s: &mut Session| {
        let p = json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Sales))", "allow_cache_abf": false});
        run(s, "dax.evaluate", p)
    };
    assert_eq!(ask(&mut s)["results"][0]["rows"][0]["[n]"], 2);
    run(&mut s, "model.refresh", json!({"tables": ["Sales"]}));
    let v = ask(&mut s);
    assert_eq!(v["results"][0]["rows"][0]["[n]"], 2);
    assert_eq!(v["data_source"], "bicraft-data");
    // the tables the refresh left out come from the backup all the same
    assert_eq!(
        shown(&mut s, &["EVALUATE ROW(\"n\", COUNTROWS(Goals))"])[0][0]["[n]"],
        2
    );
}

/// A PBIX saved as a project and opened again reads its cache as it is: what the project's text leaves out or
/// writes otherwise is no edit, no table is read again and nothing computed again. Also on the files of
/// `BICRAFT_TESTDATA` when it is set.
#[test]
fn a_project_nobody_edited_reads_its_cache_as_it_is() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut all = vec![fixtures.join("fixtures/far-keys/offsets.pbix")];
    let mut folders = vec![(fixtures.join("vectors/older-versions"), 1)];
    folders.extend(bicraft_env::var("BICRAFT_TESTDATA").ok().map(|d| (d.into(), 0)));
    while let Some((folder, deep)) = folders.pop() {
        for e in std::fs::read_dir(folder).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() && deep > 0 {
                folders.push((path, deep - 1));
            } else if path.extension().is_some_and(|x| x == "pbix") {
                all.push(path);
            }
        }
    }
    assert!(all.len() > 5);
    let dir = TempDir::new("engine-newest-rows-unedited");
    for (i, pbix) in all.iter().enumerate() {
        for format in ["tmdl", "tmsl"] {
            let project = dir.join(format!("{i}{format}/Shop.pbip"));
            let p = json!({"path": project, "format": format!("pbip-{format}")});
            run(&mut open(pbix), "file.save_as", p);
            let s = open(&project);
            let n = super::of(&s).unwrap();
            assert_eq!(n.view, None, "{} as {format}", pbix.display());
            assert!(n.kept.is_empty() && super::older(&s).is_empty());
        }
    }
}
