use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use crate::Session;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// Writes `file`, modified `ago` before now.
fn write(file: &Path, text: &str, ago: u64) {
    std::fs::write(file, text).unwrap();
    let f = std::fs::File::options().append(true).open(file).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(ago))
        .unwrap();
}

/// A session with a table imported from a file, and how many times a query ran for a question.
struct Imported {
    name: String,
    dir: TempDir,
    s: Session,
    ran: Arc<AtomicUsize>,
}

impl Imported {
    fn new(ago: u64) -> Self {
        Self::named("A", ago)
    }

    fn named(name: &str, ago: u64) -> Self {
        let dir = TempDir::new("read-rows");
        let file = dir.path().join("a.csv");
        write(&file, "Id,Name\n1,one \n2,Two\n3,two\n,\n", ago);
        let m = format!(
            "let S = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
             H = Table.PromoteHeaders(S), \
             T = Table.TransformColumnTypes(H, {{{{\"Id\", Int64.Type}}, {{\"Name\", type text}}}}) in T",
            file.display().to_string().replace('\\', "/")
        );
        let mut s = Session::new();
        let ran = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&ran);
        s.set_loading(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
        });
        run(&mut s, "model.new", json!({"name": "m", "culture": "en-US"}));
        let import = json!({"name": name, "m": m, "data_root": dir.path()});
        run(&mut s, "table.import", import);
        let name = name.to_string();
        Imported { name, dir, s, ran }
    }

    fn file(&self) -> PathBuf {
        self.dir.path().join("a.csv")
    }

    /// The rows, and the queries run to have them.
    fn rows(&mut self) -> (Value, usize) {
        let before = self.ran.load(Ordering::Relaxed);
        let t = &self.name;
        let query = json!({"query": format!("EVALUATE '{t}' ORDER BY '{t}'[Id], '{t}'[Name]")});
        let out = run(&mut self.s, "dax.evaluate", query);
        let ran = self.ran.load(Ordering::Relaxed) - before;
        (out["results"][0]["rows"].clone(), ran)
    }
}

/// The first question about a table just imported has the rows the import read, the same as those its query
/// gives; other questions have those.
#[test]
fn the_first_question_has_the_rows_an_import_read() {
    let mut a = Imported::new(60);
    let (rows, ran) = a.rows();
    assert_eq!(ran, 0, "the file was read again");
    assert_eq!(a.rows(), (rows.clone(), 0));
    // a file modified a moment ago may change under the same time: its rows are not kept
    let mut b = Imported::new(0);
    assert_eq!(b.rows(), (rows, 1));
}

/// A question makes ready the columns it reads and no other; what is left is made in the background once the
/// session is idle, and only when the command's answer was sent; every answer is the one of a table loaded whole.
#[test]
fn a_question_makes_ready_the_columns_it_reads() {
    // (such a table is read back whole when the tests ask for it)
    if bicraft_env::var("BICRAFT_TABLE_READ_BACK").is_ok_and(|v| v.trim() == "1") {
        return;
    }
    let mut a = Imported::new(60);
    let ready = |a: &Imported| crate::preview::ready_columns(&a.s, "a");
    let ask = |a: &mut Imported, dax: &str| {
        let out = run(
            &mut a.s,
            "dax.evaluate",
            json!({"query": format!("EVALUATE ROW(\"x\", {dax})")}),
        );
        out["results"][0]["rows"][0].clone()
    };
    assert_eq!(ask(&mut a, "COUNTROWS(A)"), json!({"[x]": 4}));
    assert!(ready(&a).is_empty(), "a count of rows reads no column");
    assert!(ask(&mut a, "MAX(A[Name])")["[x]"].is_string());
    assert_eq!(ready(&a), ["name"]);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(ready(&a), ["name"], "nothing goes on before the answer is sent");
    a.s.background_work();
    for _ in 0..1000 {
        if ready(&a).len() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(ready(&a), ["id", "name"]);
    let (rows, ran) = a.rows();
    assert_eq!((rows, ran), (Imported::new(0).rows().0, 0));
}

/// The columns that a question and the measures it calls name are made ready together, before any is read: here one
/// that no branch taken reads. (With one thread, or under a memory limit, each is when it is read.)
#[test]
fn the_columns_a_question_names_are_made_ready_together() {
    let read_back = bicraft_env::var("BICRAFT_TABLE_READ_BACK").is_ok_and(|v| v.trim() == "1");
    if read_back || bicraft_scan::configured_threads() < 2 || bicraft_mem::global().limit().is_some() {
        return;
    }
    let mut a = Imported::new(60);
    let inner = json!({"table": "A", "name": "Longest", "expression": "MAX(A[Name])"});
    run(&mut a.s, "measure.add", inner);
    let outer = "IF(COUNTROWS(A) > 100, [Longest], SUM(A[Id]))";
    run(
        &mut a.s,
        "measure.add",
        json!({"table": "A", "name": "Told", "expression": outer}),
    );
    let out = run(
        &mut a.s,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"x\", [Told])"}),
    );
    assert_eq!(out["results"][0]["rows"][0]["[x]"].as_f64(), Some(6.0));
    let ready = crate::preview::ready_columns(&a.s, "a");
    assert!(ready.contains(&"name".to_string()), "{ready:?}");
}

/// The rows that filters leave of an imported table are counted by a column the question reads anyway, the one that
/// relates it to the table filtered, not by the first, a long text here.
#[test]
fn a_count_of_an_imported_table_reads_no_large_column() {
    if bicraft_env::var("BICRAFT_TABLE_READ_BACK").is_ok_and(|v| v.trim() == "1") {
        return;
    }
    let dir = TempDir::new("read-rows-count");
    let row = |i: usize| {
        format!(
            "{},{},{}\n",
            "long text ".repeat(9) + &i.to_string(),
            i % 3,
            i % 2
        )
    };
    let text: String = std::iter::once("Text,Kind,Flag\n".to_string())
        .chain((0..300).map(row))
        .collect();
    write(&dir.path().join("a.csv"), &text, 60);
    let file = dir.path().join("a.csv").display().to_string().replace('\\', "/");
    let m = format!(
        "let S = Csv.Document(File.Contents(\"{file}\"), [Delimiter=\",\", Encoding=65001]), H = \
         Table.PromoteHeaders(S), T = Table.TransformColumnTypes(H, {{{{\"Text\", type text}}, {{\"Kind\", \
         Int64.Type}}, {{\"Flag\", Int64.Type}}}}) in T"
    );
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "m", "culture": "en-US"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "A", "m": m, "data_root": dir.path()}),
    );
    write(&dir.path().join("d.csv"), "Id,Name\n0,a\n1,b\n2,c\n", 60);
    let file = dir.path().join("d.csv").display().to_string().replace('\\', "/");
    let m = format!(
        "let S = Csv.Document(File.Contents(\"{file}\"), [Delimiter=\",\", Encoding=65001]), H = \
         Table.PromoteHeaders(S), T = Table.TransformColumnTypes(H, {{{{\"Id\", Int64.Type}}, {{\"Name\", type \
         text}}}}) in T"
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "D", "m": m, "data_root": dir.path()}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "A[Kind]", "to": "D[Id]"}),
    );
    let mut ask = |dax: &str| {
        let out = run(
            &mut s,
            "dax.evaluate",
            json!({"query": format!("EVALUATE {dax}")}),
        );
        let rows = out["results"][0]["rows"].as_array().map_or(0, Vec::len);
        (rows, crate::preview::ready_columns(&s, "a"))
    };
    assert_eq!(ask("ROW(\"x\", COUNTROWS(A))"), (1, vec![]));
    let kind = vec!["kind".to_string()];
    let by_name = "SUMMARIZECOLUMNS(D[Name], \"n\", COUNTROWS(A))";
    assert_eq!(ask(by_name), (3, kind));
}

/// What a question has loaded of a table never saved stays through `dax.clear_cache` and through an edit of a
/// measure, whatever the letters of the table's name: the query is not run again.
#[test]
fn the_rows_of_an_unsaved_table_stay_when_the_caches_are_emptied() {
    for name in ["A", "Écritures", "ΣΑΣ"] {
        let mut a = Imported::named(name, 60);
        let (rows, _) = a.rows();
        std::fs::remove_file(a.file()).unwrap();
        run(&mut a.s, "dax.clear_cache", json!({}));
        assert_eq!(a.rows(), (rows.clone(), 0), "{name}");
        let measure = json!({"table": name, "name": "N", "expression": "1"});
        run(&mut a.s, "measure.add", measure);
        assert_eq!(a.rows(), (rows, 0), "{name}, after an edit");
    }
}

/// The check of the "one" side of a relationship takes the rows the import read, which stay for the first
/// question, and says of a column what reading its rows one by one says.
#[test]
fn a_relationship_is_checked_on_the_rows_an_import_read() {
    let texts = |n: usize| (0..n).map(|i| format!("K{i:04}")).collect::<Vec<_>>();
    let odd = |at: usize, with: &str| {
        let mut all = texts(300);
        all[at] = with.into();
        all
    };
    let numbers = |n: i64| {
        (0..n)
            .map(|i| (i * 7919 % 100_003).to_string())
            .collect::<Vec<_>>()
    };
    let mut twice = numbers(300);
    twice[299] = twice[5].clone();
    let cases = [
        (texts(300), "type text", None),
        (odd(7, "k0008"), "type text", Some("duplicate values (row 9)")),
        (odd(9, "K0008 "), "type text", Some("duplicate values (row 10)")),
        (odd(299, ""), "type text", Some("blank value (row 300)")),
        (numbers(300), "Int64.Type", None),
        (numbers(300), "type number", None),
        (twice.clone(), "Int64.Type", Some("duplicate values (row 300)")),
        (twice, "Currency.Type", Some("duplicate values (row 300)")),
    ];
    for (keys, ty, problem) in cases {
        let dir = TempDir::new("one-side");
        write(
            &dir.path().join("one.csv"),
            &format!("Id\n{}\n", keys.join("\n")),
            60,
        );
        write(&dir.path().join("many.csv"), &format!("Id\n{}\n", keys[0]), 60);
        let mut s = Session::new();
        let ran = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&ran);
        s.set_loading(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
        });
        run(&mut s, "model.new", json!({"name": "m", "culture": "en-US"}));
        // (of numbers, an empty cell is blank already, and a replacement has the rows made whole, which are not kept)
        let blanks = match ty {
            "type text" => "Table.ReplaceValue(H, \"\", null, Replacer.ReplaceValue, {\"Id\"})",
            _ => "H",
        };
        for name in ["one", "many"] {
            let file = dir.path().join(format!("{name}.csv"));
            let m = format!(
                "let S = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
                 H = Table.PromoteHeaders(S), \
                 N = {blanks}, \
                 T = Table.TransformColumnTypes(N, {{{{\"Id\", {ty}}}}}, \"en-US\") in T",
                file.display().to_string().replace('\\', "/")
            );
            let import = json!({"name": name, "m": m, "data_root": dir.path()});
            run(&mut s, "table.import", import);
        }
        let ends = json!({"from": "many[Id]", "to": "one[Id]"});
        let said = s.execute("relationship.add", &ends);
        let said = said.map_or_else(|e| e, |v| v.to_string());
        match problem {
            Some(why) => assert!(said.contains(why), "{ty}: {said}"),
            None => assert!(!said.contains("values (row"), "{ty}: {said}"),
        }
        assert_eq!(ran.load(Ordering::Relaxed), 0, "{ty}: the file was read again");
        let count = json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(one))"});
        let out = run(&mut s, "dax.evaluate", count);
        assert_eq!(out["results"][0]["rows"][0]["[n]"], json!(300));
        assert_eq!(ran.load(Ordering::Relaxed), 0, "{ty}: the file was read again");
    }
}

/// The whole numbers of a Parquet file are seen to be keys as they were read: the check gives them no code, and names the row of
/// one that is there twice, or is blank, as it does of others.
#[test]
fn a_relationship_gives_no_code_to_the_keys_of_a_parquet_file() {
    use bicraft_parquet::write::{Column, File};
    const ROWS: i64 = 100_000;
    let ids = || (0..ROWS).map(|i| Some(i * 7919 % 100_003)).collect::<Vec<_>>();
    let odd = |at: usize, with: Option<i64>| {
        let mut all = ids();
        all[at] = with;
        all
    };
    let cases = [
        (ids(), None),
        (odd(99_999, Some(7919)), Some("duplicate values (row 100000)")),
        (odd(70_000, None), Some("blank value (row 70001)")),
    ];
    for (ids, problem) in cases {
        let dir = TempDir::new("one-side-parquet");
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "m", "culture": "en-US"}));
        for (name, ids) in [("many", vec![Some(0)]), ("one", ids)] {
            let file = dir.path().join(format!("{name}.parquet"));
            let more = ids.iter().map(|_| Some(1)).collect();
            let columns = File::new().group_rows(40_000);
            let columns = columns
                .column(Column::int64("Id", ids))
                .column(Column::int64("N", more));
            std::fs::write(&file, columns.to_bytes()).unwrap();
            let before = SystemTime::now() - Duration::from_secs(60);
            let written = std::fs::File::options().write(true).open(&file).unwrap();
            written.set_modified(before).unwrap();
            let path = file.display().to_string().replace('\\', "/");
            let m = format!("let S = Parquet.Document(File.Contents(\"{path}\")) in S");
            let import = json!({"name": name, "m": m, "data_root": dir.path()});
            run(&mut s, "table.import", import);
        }
        let said = s.execute("relationship.add", &json!({"from": "many[Id]", "to": "one[Id]"}));
        let said = said.map_or_else(|e| e, |v| v.to_string());
        match problem {
            Some(why) => assert!(said.contains(why), "{said}"),
            None => {
                assert!(!said.contains("values (row"), "{said}");
                let codes = |kept: &mut Vec<super::Read>| {
                    let one = kept.iter().find(|r| r.table == "one").unwrap();
                    one.columns[0].1.numbered().len()
                };
                assert_eq!(s.read_rows.with(codes), 0, "nobody asked for their codes");
            }
        }
    }
}

/// The rows of a query evaluated whole (a sort, a pivot) are kept for the first question as those read by columns are.
#[test]
fn rows_an_import_was_given_whole_are_kept() {
    let sorted = |a: &Imported| {
        let file = a.file().display().to_string().replace('\\', "/");
        format!(
            "let S = Csv.Document(File.Contents(\"{file}\"), [Delimiter=\",\", Encoding=65001]), H = \
             Table.PromoteHeaders(S), T = Table.TransformColumnTypes(H, {{{{\"Id\", Int64.Type}}, {{\"Name\", type \
             text}}}}), O = Table.Buffer(Table.Sort(T, {{{{\"Id\", Order.Ascending}}}})) in O"
        )
    };
    let mut a = Imported::new(60);
    let expected = a.rows().0;
    let m = sorted(&a);
    run(
        &mut a.s,
        "table.import",
        json!({"name": "Whole", "m": m, "data_root": a.dir.path()}),
    );
    a.name = "Whole".into();
    let (rows, ran) = a.rows();
    assert_eq!(ran, 0, "the file was read again");
    assert_eq!(
        rows.to_string().replace("Whole[", "A["),
        expected.to_string(),
        "the rows are those of the other table"
    );
}

/// Importing a table, or changing the query of one, leaves the loaded rows of the others: their queries are not run again.
/// Those of a query that reads the one changed are.
#[test]
fn another_import_leaves_the_rows_a_question_loaded() {
    let mut a = Imported::new(60);
    let (rows, _) = a.rows();
    std::fs::remove_file(a.file()).unwrap();
    let import = |s: &mut Session, name: &str, m: &str| {
        run(s, "table.import", json!({"name": name, "m": m}));
    };
    import(&mut a.s, "B", "#table(type table [N = Int64.Type], {{1}, {2}})");
    assert_eq!(a.rows(), (rows.clone(), 0));
    // (a table read from another's query follows it)
    import(
        &mut a.s,
        "C",
        "Table.AddColumn(B, \"Two\", each [N] * 2, Int64.Type)",
    );
    let c = |s: &mut Session| {
        let out = run(s, "dax.evaluate", json!({"query": "EVALUATE C ORDER BY C[N]"}));
        out["results"][0]["rows"].to_string()
    };
    assert!(c(&mut a.s).contains("4"));
    let other = json!({"name": "B", "m": "#table(type table [N = Int64.Type], {{7}})"});
    run(&mut a.s, "table.set_data", other);
    assert_eq!(c(&mut a.s), r#"[{"C[N]":7,"C[Two]":14}]"#);
    assert_eq!(a.rows(), (rows, 0));
}

/// Rows read before something they depend on changed are not given: the file, its time alone, the query's
/// options, the columns.
#[test]
fn rows_read_before_a_change_are_read_again() {
    let mut a = Imported::new(60);
    write(&a.file(), "Id,Name\n7,seven\n", 30);
    let (rows, ran) = a.rows();
    assert_eq!((ran, rows.as_array().map(Vec::len)), (1, Some(1)), "{rows}");

    let mut a = Imported::new(60);
    write(&a.file(), &std::fs::read_to_string(a.file()).unwrap(), 30);
    assert_eq!(a.rows().1, 1);

    let mut a = Imported::new(60);
    run(
        &mut a.s,
        "column.set",
        json!({"table": "A", "name": "Id", "data_type": "double"}),
    );
    assert_eq!(a.rows().1, 1);

    let mut a = Imported::new(60);
    std::fs::remove_file(a.file()).unwrap();
    let gone = a.s.execute("dax.evaluate", &json!({"query": "EVALUATE A"}));
    assert!(gone.is_err(), "{gone:?}");
}

/// A save reads the tables itself: the rows kept are let go of first, and what is saved is what was read.
#[test]
fn a_save_lets_go_of_the_rows_read() {
    let mut a = Imported::new(60);
    let path = a.dir.path().join("a.pbix");
    run(&mut a.s, "report.new", json!({}));
    run(
        &mut a.s,
        "file.save_as",
        json!({"path": path, "data_root": a.dir.path()}),
    );
    assert_eq!(format!("{:?}", a.s.read_rows), "ReadRows(0)");
    let rows = a.rows().0;
    assert_eq!(rows, Imported::new(60).rows().0);
}

/// G838: a save writes the rows an import read without reading the file again, unless it changed since. A question asked before the save
/// took them, and the file was read again (G835).
#[test]
fn a_save_writes_the_rows_an_import_read() {
    for (touched, asked) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut a = Imported::new(60);
        if asked {
            // (one column made ready, and not the other)
            let q = json!({"query": "EVALUATE ROW(\"n\", SUM(A[Id]))"});
            run(&mut a.s, "dax.evaluate", q);
        }
        let modified = std::fs::metadata(a.file()).unwrap().modified().unwrap();
        // (other rows under the size and the time the file had: only a second read would see them)
        let text = std::fs::read_to_string(a.file()).unwrap().replace("Two", "Six");
        std::fs::write(a.file(), text).unwrap();
        let time = if touched {
            SystemTime::now() - Duration::from_secs(9)
        } else {
            modified
        };
        let f = std::fs::File::options().append(true).open(a.file()).unwrap();
        f.set_modified(time).unwrap();
        let path = a.dir.path().join("a.pbix");
        run(&mut a.s, "report.new", json!({}));
        let save = json!({"path": path, "data_root": a.dir.path()});
        run(&mut a.s, "file.save_as", save);
        std::fs::remove_file(a.file()).unwrap();
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        let out = run(
            &mut s,
            "dax.evaluate",
            json!({"query": "EVALUATE A ORDER BY A[Id]"}),
        );
        let rows = out["results"][0]["rows"].to_string();
        assert_eq!(rows.contains("Six"), touched, "{rows}");
        assert_eq!(rows.contains("Two"), !touched, "{rows}");
    }
}

/// What a save writes of the rows that a question took is what it writes of the file read again, each column the same to the byte:
/// texts that are one but for their case, and numbers, dates and blanks among them.
#[test]
fn a_save_after_a_question_writes_the_same_columns() {
    let dir = TempDir::new("read-rows-same");
    let file = dir.path().join("a.csv");
    let mut text = String::from("Id,Name,Price,Day\n");
    for i in 0..3_000usize {
        let name = [
            format!("name {}", i % 700),
            format!("Name {}", i % 900),
            String::new(),
        ][i % 3]
            .clone();
        text += &format!(
            "{},{name},{}.{},2024-{:02}-11\n",
            i * 7 % 1_000,
            i % 90,
            i % 7,
            1 + i % 12
        );
    }
    write(&file, &text, 60);
    let m = format!(
        "let S = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
         H = Table.PromoteHeaders(S), T = Table.TransformColumnTypes(H, {{{{\"Id\", Int64.Type}}, \
         {{\"Name\", type text}}, {{\"Price\", type number}}, {{\"Day\", type date}}}}, \"en-US\") in T",
        file.display().to_string().replace('\\', "/")
    );
    let saved = |name: &str, asked: bool| {
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "m", "culture": "en-US"}));
        let import = json!({"name": "A", "m": m, "data_root": dir.path()});
        run(&mut s, "table.import", import);
        run(&mut s, "report.new", json!({}));
        if asked {
            let q = json!({"query": "EVALUATE SUMMARIZECOLUMNS(A[Name], A[Day], \"n\", SUM(A[Id]), \"p\", SUM(A[Price]))"});
            run(&mut s, "dax.evaluate", q);
        } else {
            s.read_rows.clear();
        }
        let before = super::TAKEN.with(std::cell::Cell::get);
        let path = dir.path().join(name);
        let save = json!({"path": path, "data_root": dir.path()});
        run(&mut s, "file.save_as", save);
        assert_eq!(
            super::TAKEN.with(std::cell::Cell::get) - before,
            usize::from(asked)
        );
        let package = bicraft_opc::Package::open(&path).unwrap();
        let part = package
            .require(bicraft_pbix::DATA_MODEL)
            .unwrap()
            .bytes()
            .unwrap();
        let backup = bicraft_xpress9::decompress_datamodel(&part, 1 << 28).unwrap();
        let abf = bicraft_abf::Abf::parse(&backup).unwrap();
        let kinds = [".idf", ".dictionary", ".hidx"];
        let held = abf
            .files()
            .iter()
            .filter(|f| kinds.iter().any(|k| f.path.ends_with(k)));
        let mut files: Vec<(String, Vec<u8>)> = held
            .map(|f| (f.path.clone(), abf.data(f).unwrap().to_vec()))
            .collect();
        files.sort();
        files
    };
    let (read, taken) = (saved("read.pbix", false), saved("taken.pbix", true));
    assert!(read.len() >= 8, "{} files", read.len());
    let names = |all: &[(String, Vec<u8>)]| all.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&read), names(&taken));
    for ((name, a), (_, b)) in read.iter().zip(&taken) {
        assert!(a == b, "{name}");
    }
}

/// G838: the rows imports read give way to a save that needs the memory they hold.
#[test]
fn a_save_without_memory_beside_the_rows_held_goes_through() {
    let dir = TempDir::new("read-rows-limit");
    // (a pool of its own: the limit does not reach the other tests of the process)
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    const LIMIT: usize = 64 << 20;
    pool.set_limit(Some(LIMIT));
    let mut s = Session::new();
    s.preview.set_memory_pool(pool);
    run(&mut s, "model.new", json!({"name": "m", "culture": "en-US"}));
    run(&mut s, "report.new", json!({}));
    // (into a file that is there: what is saved is then counted in the session's pool)
    let path = dir.path().join("a.pbix");
    run(&mut s, "file.save_as", json!({"path": path}));
    import_numbers(&mut s, dir.path(), "First", 300);
    import_numbers(&mut s, dir.path(), "Last", 9_000);
    // as if the rows written last took all the memory there is
    s.read_rows.with(|kept| {
        let last = kept.last_mut().unwrap();
        let more = LIMIT - pool.stats().used;
        last.held.grow(more, None, &mut |_| 0).unwrap();
    });
    let out = s.execute("file.save", &json!({}));
    assert!(out.is_ok(), "{out:?}");
    assert_eq!(pool.stats().used, 0, "every reservation is given back");
}

/// G438: a save that gives up a calculated table and starts again counts the rows of its second try alone.
#[test]
fn a_save_that_starts_again_counts_its_rows_once() {
    let dir = TempDir::new("read-rows-again");
    // the least room beside what the session holds that the save wants
    let wants = |fails: bool| {
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        pool.set_limit(Some(1 << 30));
        let mut s = Session::new();
        s.preview.set_memory_pool(pool);
        run(&mut s, "model.new", json!({"name": "m", "culture": "en-US"}));
        run(&mut s, "report.new", json!({}));
        let table = |name: &str, rows: &str| json!({"name": name, "m": format!("#table(type table [K = Int64.Type, V = Int64.Type], {rows})")});
        run(&mut s, "table.import", table("One", "{{1, 10}, {2, 20}}"));
        run(&mut s, "table.import", table("Many", "{{1, 5}, {2, 6}, {2, 7}}"));
        let ends = json!({"from": "Many[K]", "to": "One[K]", "name": "keys"});
        run(&mut s, "relationship.add", ends);
        let dax = "SELECTCOLUMNS(Many, \"R\", RELATED(One[V]))";
        run(&mut s, "table.import", json!({"name": "Rates", "dax": dax}));
        let path = dir.path().join(format!("{fails}.pbix"));
        run(&mut s, "file.save_as", json!({"path": path}));
        // (computed no more: its rows stay, under the new name of their column)
        if fails {
            run(
                &mut s,
                "relationship.set",
                json!({"name": "keys", "active": false}),
            );
        }
        run(
            &mut s,
            "column.rename",
            json!({"table": "Rates", "name": "R", "new_name": "Rate"}),
        );
        // (a write keeps the rows of a key beside its files)
        import_numbers(&mut s, dir.path(), "Big", 200_000);
        import_numbers(&mut s, dir.path(), "Few", 10);
        let ends = json!({"from": "Few[Id]", "to": "Big[Id]"});
        run(&mut s, "relationship.add", ends);
        let used = pool.stats().used;
        let mut room = 1 << 20;
        loop {
            assert!(room < 1 << 30, "never saved");
            pool.set_limit(Some(used + room));
            if let Ok(out) = s.execute("file.save", &json!({})) {
                let kept = out["warnings"].to_string().contains("keeps the values it had");
                assert_eq!(kept, fails, "{out}");
                return room;
            }
            room += room / 16;
        }
    };
    let (once, again) = (wants(false), wants(true));
    assert!(
        again < once + once / 8,
        "{once} bytes wanted for one try, {again} for two"
    );
}

/// Imports a table of the whole numbers under `rows`, from a file.
fn import_numbers(s: &mut Session, dir: &Path, name: &str, rows: usize) {
    let file = dir.join(format!("{name}.csv"));
    let rows: String = (0..rows).map(|i| format!("{i}\n")).collect();
    write(&file, &format!("Id\n{rows}"), 60);
    let m = format!(
        "let S = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
         H = Table.PromoteHeaders(S), T = Table.TransformColumnTypes(H, {{{{\"Id\", Int64.Type}}}}) in T",
        file.display().to_string().replace('\\', "/")
    );
    run(s, "table.import", json!({"name": name, "m": m, "data_root": dir}));
}

/// G838: a save takes the rows of every table the imports read; with little memory left it holds, while it
/// writes the largest, those of no other large one, and reads that one again.
#[test]
fn a_save_holds_no_large_table_beside_the_largest_without_the_memory() {
    for tight in [false, true] {
        let dir = TempDir::new("read-rows-spare");
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        pool.set_limit(Some(64 << 20));
        let mut s = Session::new();
        s.preview.set_memory_pool(pool);
        run(&mut s, "model.new", json!({"name": "m", "culture": "en-US"}));
        run(&mut s, "report.new", json!({}));
        let sizes = [("Few", 300), ("Most", 9_000), ("Many", 6_000), ("Least", 9)];
        for (name, rows) in sizes {
            import_numbers(&mut s, dir.path(), name, rows);
        }
        let names = |s: &Session| {
            s.read_rows
                .with(|kept| kept.iter().map(|r| r.table.clone()).collect::<Vec<_>>())
        };
        assert_eq!(names(&s), ["Few", "Most", "Many", "Least"]);
        // (all but a little of the memory taken by something else)
        let mut taken = pool.empty(bicraft_mem::Class::Query);
        if tight {
            taken.try_grow(pool.left() - 1000).unwrap();
        }
        s.read_rows.spare(s.model.as_ref(), pool);
        drop(taken);
        let many: &[&str] = if tight { &[] } else { &["Many"] };
        assert_eq!(names(&s), [&["Few", "Most"], many, &["Least"]].concat());
        // (another first row under the size and the time each file had: only a second read would see it)
        for (name, _) in sizes {
            let file = dir.path().join(format!("{name}.csv"));
            let modified = std::fs::metadata(&file).unwrap().modified().unwrap();
            let text = std::fs::read_to_string(&file).unwrap().replacen("\n0", "\n5", 1);
            std::fs::write(&file, text).unwrap();
            let f = std::fs::File::options().append(true).open(&file).unwrap();
            f.set_modified(modified).unwrap();
        }
        let path = dir.path().join("a.pbix");
        let save = json!({"path": path, "data_root": dir.path()});
        run(&mut s, "file.save_as", save);
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        for (name, rows) in sizes {
            let query = json!({"query": format!("EVALUATE ROW(\"n\", SUM('{name}'[Id]))")});
            let out = run(&mut s, "dax.evaluate", query);
            let again = if tight && name == "Many" { 5 } else { 0 };
            let sum = rows * (rows - 1) / 2 + again;
            assert_eq!(
                out["results"][0]["rows"][0],
                json!({"[n]": sum}),
                "{name}, tight: {tight}"
            );
        }
    }
}

/// Questions about texts with a value for each row read them where they are: none asks for all of them written
/// out one by one, and the answers are those of the same texts held so.
#[test]
fn questions_read_the_texts_where_they_are() {
    // (enough of them for a loaded column to leave them where they were read; each twice, it does not)
    const ROWS: usize = 150_000;
    let dir = TempDir::new("read-rows-texts");
    let text = |i: usize| {
        format!(
            "{}{:06}É",
            if i.is_multiple_of(3) { "Aa" } else { "aB" },
            i * 7919 % 1_000_003
        )
    };
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "m", "culture": "en-US"}));
    let rows: String = (0..ROWS)
        .map(|i| format!("{i},{},{}\n", i % 100, text(i)))
        .collect();
    for (name, times) in [("Apart", 1), ("Twice", 2)] {
        let file = dir.path().join(format!("{name}.csv"));
        write(&file, &format!("Id,Group,Name\n{}", rows.repeat(times)), 60);
        let m = format!(
            "let S = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
             H = Table.PromoteHeaders(S), T = Table.TransformColumnTypes(H, {{{{\"Id\", Int64.Type}}, \
             {{\"Group\", Int64.Type}}, {{\"Name\", type text}}}}) in T",
            file.display().to_string().replace('\\', "/")
        );
        let import = json!({"name": name, "m": m, "data_root": dir.path()});
        run(&mut s, "table.import", import);
    }
    let mut ask = |table: &str, query: &str| {
        let first = if table == "Twice" { "8" } else { "4" };
        let query = format!("EVALUATE {}", query.replace('#', table).replace('@', first));
        let out = run(
            &mut s,
            "dax.evaluate",
            json!({"query": query, "max_rows": 100_000}),
        );
        let rows = out["results"][0]["rows"].as_array().unwrap().clone();
        (rows.len(), json!(rows).to_string().replace(table, "#"))
    };
    let lower: Vec<String> = (0..ROWS).map(|i| text(i).to_lowercase()).collect();
    let holding = |holds: &dyn Fn(&str) -> bool| lower.iter().filter(|t| holds(t)).count();
    let all = "SELECTCOLUMNS(CALCULATETABLE(#, #[Id] < 40), \"n\", #[Name])";
    let names: Vec<String> = (0..40).map(|i| json!({"[n]": text(i)}).to_string()).collect();
    assert_eq!(ask("Apart", all), (40, format!("[{}]", names.join(","))));
    for (query, count) in [
        (
            "DISTINCT(SELECTCOLUMNS(FILTER(#, CONTAINSSTRING(#[Name], \"b0012\")), \"n\", #[Name])) ORDER BY [n]",
            holding(&|t| t.contains("b0012")),
        ),
        (
            "CALCULATETABLE(VALUES(#[Name]), #[Name] >= \"ab5\", \"AB501\" > #[Name]) ORDER BY #[Name]",
            holding(&|t| ("ab5".."ab501").contains(&t)),
        ),
        (
            "CALCULATETABLE(VALUES(#[Name]), #[Name] <= \"aa001\" || NOT #[Name] < \"ab999\") ORDER BY #[Name]",
            holding(&|t| t <= "aa001" || t >= "ab999"),
        ),
        (
            "DISTINCT(SELECTCOLUMNS(TOPN(@, #, #[Name], DESC), \"n\", #[Name])) ORDER BY [n]",
            4,
        ),
        (
            "SUMMARIZECOLUMNS(#[Group], \"least\", MIN(#[Name]), \"last\", MAX(#[Name])) ORDER BY #[Group]",
            100,
        ),
    ] {
        let apart = ask("Apart", query);
        assert!(count > 3 && apart.0 == count, "{query}: {count}, {}", apart.0);
        assert_eq!(apart, ask("Twice", query), "{query}");
    }
    let names = crate::preview::loaded_column(&s, "apart", "name").unwrap();
    assert!(names.values.in_place());
    assert!(!names.values.written_out(), "the texts were copied out");
}

/// A session whose memory limit is `limit` bytes, a table of 60,000 rows of names and keys of their own imported
/// in it: what the import gives, and the pool it reserves against.
fn many_rows(limit: usize) -> (Imported, Value, &'static bicraft_mem::Pool) {
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    pool.set_limit(Some(limit));
    let mut a = Imported::new(60);
    a.s.preview.set_memory_pool(pool);
    let mut text = String::from("Id,Name\n");
    for i in 0..60_000u64 {
        text.push_str(&format!("{},name {}\n", i * 7_919 % 1_000_003, i * 31));
    }
    let file = a.dir.path().join("many.csv");
    write(&file, &text, 60);
    let m = format!(
        "let S = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
         H = Table.PromoteHeaders(S), \
         T = Table.TransformColumnTypes(H, {{{{\"Id\", Int64.Type}}, {{\"Name\", type text}}}}) in T",
        file.display().to_string().replace('\\', "/")
    );
    let import = json!({"name": "Many", "m": m, "data_root": a.dir.path()});
    let said = run(&mut a.s, "table.import", import);
    (a, said, pool)
}

const COUNTED: &str = "EVALUATE ROW(\"n\", COUNTROWS(Many), \"d\", DISTINCTCOUNT(Many[Name]))";

impl Imported {
    /// The answer to [`COUNTED`], and the queries run to have it.
    fn counted(&mut self) -> (Result<Value, String>, usize) {
        let before = self.ran.load(Ordering::Relaxed);
        let said = self.s.execute("dax.evaluate", &json!({ "query": COUNTED }));
        let ran = self.ran.load(Ordering::Relaxed) - before;
        (said.map(|v| v["results"][0]["rows"].clone()), ran)
    }
}

/// G845: a table that the memory limit cannot hold is told by its import, in one sentence with what is missing;
/// questions about it have that sentence, and its file is not read again for them. With more memory they are
/// answered.
#[test]
fn a_table_that_cannot_be_held_is_told_once_by_its_import() {
    let (mut a, said, pool) = many_rows(600 << 10);
    let warnings = said["warnings"].as_array().unwrap();
    let why = warnings
        .iter()
        .filter_map(Value::as_str)
        .find(|w| w.contains("cannot be held"));
    let why = why.unwrap_or_else(|| panic!("{said}")).to_string();
    assert!(
        why.contains("table 'Many'") && why.contains("more than is left"),
        "{why}"
    );
    assert_eq!(said["rows"], 60_000);
    for _ in 0..2 {
        let (answer, ran) = a.counted();
        assert!(answer.unwrap_err().contains(&why));
        assert_eq!(ran, 0, "the file was read again");
    }
    // the other table is asked as before
    assert_eq!(a.rows().0.as_array().unwrap().len(), 4);
    pool.set_limit(Some(64 << 20));
    a.s.preview.set_memory_pool(pool);
    let (answer, ran) = a.counted();
    assert_eq!(answer.unwrap(), json!([{"[n]": 60_000, "[d]": 60_000}]));
    assert_eq!(ran, 1);
}

/// On a server too, which keeps nothing of an import: the one that is too large says so, another says nothing.
#[test]
fn a_servers_import_tells_a_table_that_cannot_be_held() {
    for (limit, told) in [(600 << 10, true), (64 << 20, false)] {
        let (a, _, pool) = many_rows(64 << 20);
        let root = a.dir.path();
        let many = a.s.model.as_ref().unwrap().table("Many").unwrap();
        let full = a
            .dir
            .path()
            .join("many.csv")
            .display()
            .to_string()
            .replace('\\', "/");
        let m = many.partitions[0]
            .expression
            .as_ref()
            .unwrap()
            .replace(&full, "many.csv");
        let mut s = Session::server(crate::ServerConfig::new(root).unwrap());
        drop(a.s);
        pool.set_limit(Some(limit));
        s.preview.set_memory_pool(pool);
        run(&mut s, "model.new", json!({"name": "M"}));
        let said = run(
            &mut s,
            "table.import",
            json!({"name": "Many", "m": m, "data_root": "."}),
        );
        let warnings = said["warnings"].to_string();
        assert_eq!(warnings.contains("cannot be held"), told, "{said}");
        assert_eq!(said["rows"], 60_000);
        assert!(
            pool.stats().used < 1 << 20,
            "rows are kept: {}",
            pool.stats().used
        );
    }
}

/// G845: the rows of a table counted against the memory limit as long as they are held: those an import keeps give
/// way to what needs their room, and those a question reads do not.
#[test]
fn the_rows_held_count_against_the_memory_limit() {
    let limit = 32 << 20;
    let (mut a, said, pool) = many_rows(limit);
    assert_eq!(said["warnings"], json!([]));
    let kept = pool.stats().used;
    assert!(kept > 60_000 * 8, "{kept}");
    // the room of the rows kept is taken: the question reads the file
    let mut other = pool.empty(bicraft_mem::Class::Io);
    other.grow(limit - kept / 2, None, &mut |_| 0).unwrap();
    assert_eq!(pool.stats().used, limit - kept / 2);
    drop(other);
    let (answer, ran) = a.counted();
    assert_eq!(
        (answer.unwrap(), ran),
        (json!([{"[n]": 60_000, "[d]": 60_000}]), 1)
    );
    let held = pool.stats().used;
    assert!(held > 60_000 * 8, "{held}");
    let said = run(&mut a.s, "dax.memory", json!({}));
    assert_eq!(said["limit"]["session_reserved_bytes"], json!(held));
    let mut other = pool.empty(bicraft_mem::Class::Io);
    assert!(other.grow(limit - held / 2, None, &mut |_| 0).is_err());
    drop(a);
    assert_eq!(pool.stats().used, 0);
}
