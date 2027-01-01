//! The tables kept between sessions (preview_kept.rs, gap G270): a session over an unchanged
//! project reads back the rows an earlier one loaded, and runs the query again after each kind of
//! change of what they came from.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use super::super::store::{ColData, LiteralTable};
use super::{In, Kept, read_back, read_file, worth_it, write_file};
use crate::Session;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn long_ago() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)
}

fn put_at(path: &Path, text: &str, at: SystemTime) {
    std::fs::write(path, text).unwrap();
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(at).unwrap();
}

/// Writes a file as if long before any load.
fn put(path: &Path, text: &str) {
    put_at(path, text, long_ago());
}

const CSV: &str = "let Source = Csv.Document(File.Contents(\"DATA/a.csv\"), [Delimiter=\",\", Encoding=65001]), \
     Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
     Typed = Table.TransformColumnTypes(Promoted, {{\"Id\", Int64.Type}, {\"Name\", type text}}), \
     Kept = Table.SelectRows(Typed, each [Id] > MinId) in Kept";
const FOLDER: &str = "let Files = Folder.Files(\"DATA\"), \
     Rows = Table.AddColumn(Files, \"Id\", each List.Sum(Binary.ToList([Content])), Int64.Type), \
     Kept = Table.SelectColumns(Rows, {\"Name\", \"Id\"}) in Kept";

/// A project whose table `A` is loaded by a query over the files of `data`, with a parameter
/// `MinId`, and a cache folder of its own.
struct Fixture {
    dir: TempDir,
}

impl Fixture {
    fn new(m: &str) -> Self {
        let dir = TempDir::new("kept-tables");
        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        put(&data.join("a.csv"), "Id,Name\n1,x\n2,\n3,z\n4,Zoé\n");
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Shop"}));
        run(
            &mut s,
            "expression.add",
            json!({"name": "MinId", "expression": "0 meta [IsParameterQuery=true, Type=\"Number\", IsParameterQueryRequired=true]"}),
        );
        let m = m.replace("DATA", &data.display().to_string().replace('\\', "/"));
        run(
            &mut s,
            "table.import",
            json!({"name": "A", "m": m, "data_root": data}),
        );
        run(
            &mut s,
            "file.save_as",
            json!({"path": dir.join("project/Shop.pbip")}),
        );
        // the project as another tool or a colleague gives it, without rows
        for f in files(&dir.join("project")) {
            if f.components().any(|c| c.as_os_str() == ".pbi") {
                std::fs::remove_file(f).unwrap();
            }
        }
        Self { dir }
    }

    fn csv(&self) -> PathBuf {
        self.dir.join("data/a.csv")
    }

    fn home(&self) -> PathBuf {
        self.dir.join("cache")
    }

    fn cache(&self) -> PathBuf {
        self.home().join("tables")
    }

    fn kept_files(&self) -> Vec<PathBuf> {
        files(&self.cache())
    }

    /// Changes the project's text files.
    fn edit(&self, from: &str, to: &str) {
        let mut n = 0;
        for f in files(&self.dir.join("project")) {
            if let Ok(t) = std::fs::read_to_string(&f)
                && t.contains(from)
            {
                std::fs::write(&f, t.replace(from, to)).unwrap();
                n += 1;
            }
        }
        assert!(n > 0, "`{from}` is not in the project");
    }

    /// The rows of `A` in a new session changed by `with`, and the queries it ran.
    fn open_with(&self, with: impl FnOnce(&mut Session)) -> (Value, usize) {
        let mut s = Session::new();
        s.set_kept_folder(self.home());
        s.kept_tables.always = true;
        let ran = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&ran);
        s.set_loading(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
        });
        run(
            &mut s,
            "file.open",
            json!({"path": self.dir.join("project/Shop.pbip"), "data_root": self.dir.join("data")}),
        );
        with(&mut s);
        let out = run(
            &mut s,
            "dax.evaluate",
            json!({"query": "EVALUATE A ORDER BY A[Id], A[Name]"}),
        );
        (out["results"][0]["rows"].clone(), ran.load(Ordering::Relaxed))
    }

    fn open(&self) -> (Value, usize) {
        self.open_with(|_| ())
    }

    /// A first session runs the query, a second gives the same rows without it.
    fn kept(&self) -> Value {
        let (first, ran) = self.open();
        assert_eq!(ran, 1);
        assert_eq!(self.open(), (first.clone(), 0));
        first
    }

    /// After a change, the query runs and gives other rows than `before`, which are kept in turn.
    fn changed(&self, before: &Value) {
        let (rows, ran) = self.open();
        assert_eq!(ran, 1, "the query runs after a change");
        assert_ne!(rows, *before, "the rows of before the change");
        assert_eq!(self.open(), (rows, 0));
    }
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(files(&p));
        } else {
            out.push(p);
        }
    }
    out
}

#[test]
fn a_file_rewritten_with_the_same_size_and_time_is_read_again() {
    let f = Fixture::new(CSV);
    let before = f.kept();
    assert_eq!(before.as_array().unwrap().len(), 4, "{before}");
    put(&f.csv(), "Id,Name\n1,x\n2,\n3,z\n5,Zoé\n");
    f.changed(&before);
}

#[test]
fn a_changed_query_parameter_or_type_runs_the_query_again() {
    let f = Fixture::new(CSV);
    let before = f.kept();
    f.edit("[Id] > MinId", "[Id] > MinId + 1");
    f.changed(&before);
    let before = f.open().0;
    f.edit("expression MinId = 0", "expression MinId = 1");
    f.changed(&before);
    let before = f.open().0;
    f.edit("dataType: int64", "dataType: string");
    f.changed(&before);
}

/// A check of one column (a relationship's key, a date table's) of a table nobody keeps reads the
/// query for that column alone, and gives the rows an earlier session kept without running it.
#[test]
fn a_check_of_one_column_takes_the_rows_kept() {
    let f = Fixture::new(CSV);
    let check = |s: &mut Session| {
        let ids = crate::preview::column_values(s, "A", "Id", 1_000)
            .unwrap()
            .unwrap();
        let want: Vec<_> = (1..=4).map(bicraft_vertipaq::CellValue::Int).collect();
        assert_eq!(ids, want);
    };
    let (rows, ran) = f.open_with(check);
    assert_eq!(ran, 2, "the column, then the table");
    assert_eq!(f.open_with(check), (rows.clone(), 0));
    put(&f.csv(), "Id,Name\n1,y\n2,\n3,z\n4,Zoé\n");
    let (changed, ran) = f.open_with(check);
    assert_ne!(changed, rows);
    assert_eq!(
        ran, 1,
        "rows kept that no longer hold: the table is read once for both"
    );
}

#[test]
fn a_folder_is_read_again_when_a_file_is_changed_added_renamed_or_removed() {
    let f = Fixture::new(FOLDER);
    let data = f.dir.join("data");
    let mut before = f.kept();
    let mut step = |change: &dyn Fn()| {
        change();
        f.changed(&before);
        before = f.open().0;
    };
    step(&|| put(&f.csv(), "Id,Name\n1,x\n2,\n3,z\n5,Zoé\n"));
    step(&|| put(&data.join("b.csv"), "Id\n"));
    step(&|| std::fs::rename(data.join("b.csv"), data.join("c.csv")).unwrap());
    step(&|| std::fs::remove_file(data.join("c.csv")).unwrap());
}

#[test]
fn a_missing_source_gives_its_error_again() {
    let f = Fixture::new(CSV);
    f.kept();
    std::fs::remove_file(f.csv()).unwrap();
    let mut s = Session::new();
    s.set_kept_folder(f.home());
    s.kept_tables.always = true;
    let path = f.dir.join("project/Shop.pbip");
    run(
        &mut s,
        "file.open",
        json!({"path": path, "data_root": f.dir.join("data")}),
    );
    let e = s.execute("dax.evaluate", &json!({"query": "EVALUATE A"}));
    assert!(e.as_ref().is_err_and(|e| e.contains("a.csv")), "{e:?}");
}

#[test]
fn a_query_that_reads_the_clock_or_access_times_is_never_kept() {
    for m in [
        "#table(type table [Id = Int64.Type, Name = text], {{1, DateTime.ToText(DateTime.LocalNow())}})",
        "Table.SelectColumns(Table.AddColumn(Folder.Files(\"DATA\"), \"Id\", each Date.Year([Date accessed]), Int64.Type), {\"Name\", \"Id\"})",
    ] {
        let f = Fixture::new(m);
        assert_eq!(f.open().1, 1);
        assert_eq!(f.kept_files(), Vec::<PathBuf>::new(), "{m}");
        assert_eq!(f.open().1, 1);
    }
}

#[test]
fn a_source_modified_as_the_load_starts_is_kept_by_a_later_session_only() {
    let f = Fixture::new(CSV);
    put_at(
        &f.csv(),
        "Id,Name\n7,x\n",
        SystemTime::now() + Duration::from_secs(60),
    );
    assert_eq!(f.open().1, 1);
    assert_eq!(f.kept_files(), Vec::<PathBuf>::new());
    put(&f.csv(), "Id,Name\n7,x\n");
    f.kept();
}

#[test]
fn a_damaged_file_is_dropped_and_the_query_runs() {
    let f = Fixture::new(CSV);
    let rows = f.kept();
    let [file] = f.kept_files().try_into().unwrap();
    let good = std::fs::read(&file).unwrap();
    // each byte in turn: no panic, and never a table
    for i in 0..good.len() {
        let mut bad = good.clone();
        bad[i] ^= 0x41;
        for b in [&bad[..], &good[..i]] {
            let slot = super::Slot {
                path: file.clone(),
                home: crate::kept_here::Home::in_folder(f.home()),
                always: true,
            };
            std::fs::write(&file, b).unwrap();
            assert!(slot.load(usize::MAX).is_none(), "byte {i}");
        }
    }
    // a huge row count is refused before anything is allocated for it
    let mut bytes = super::MAGIC.to_vec();
    for n in [0u64, u64::MAX / 8, 1, 0, 1] {
        bytes.extend_from_slice(&n.to_le_bytes());
    }
    // (values one by one, the blank alone, a code a row)
    bytes.extend_from_slice(&[0, 0, 0]);
    let mut r = In::new(&bytes[..], bytes.len() as u64 + 4, super::MAX_STR);
    assert!(matches!(read_file(&mut r, usize::MAX), Kept::Stale));
    std::fs::write(&file, &good[..good.len() / 2]).unwrap();
    assert_eq!(f.open(), (rows, 1));
}

/// A table with a column of each form a file holds.
fn every_form() -> LiteralTable {
    use bicraft_vertipaq::CellValue;
    let of = |f: &dyn Fn(i64) -> CellValue| {
        let c = ColData::from_kept((0..150).map(f).collect()).unwrap();
        assert!(c.codes.as_packed().is_some());
        Arc::new(c)
    };
    let mut columns = std::collections::HashMap::new();
    columns.insert("key".to_string(), of(&CellValue::Int));
    columns.insert("amount".to_string(), of(&|i| CellValue::Decimal(i * i % 97)));
    columns.insert("few".to_string(), of(&|i| CellValue::Real((i % 3) as f64)));
    columns.insert("run".to_string(), of(&|i| CellValue::Bool(i > 90)));
    columns.insert(
        "name".to_string(),
        of(&|i| CellValue::Text(format!("é{}", i % 40))),
    );
    columns.insert("blank".to_string(), of(&|_| CellValue::Null));
    LiteralTable::of(150, columns)
}

/// The rows and the columns of a file of it, for the fuzzers: no source.
pub(crate) fn seed() -> Vec<u8> {
    let mut file = Vec::new();
    write_file(&mut file, &every_form(), &[], u64::MAX).unwrap();
    file.split_off(super::MAGIC.len() + 8)
}

/// A table of compressed codes, typed numbers and pooled texts reads back as itself; none of its bytes changed,
/// nor any end cut off, makes the reader panic, and what is still a table then has all of its rows.
#[test]
fn a_damaged_table_of_many_rows_is_refused_or_whole() {
    let table = every_form();
    let again = read_back(&table).unwrap();
    assert_eq!(again.rows, 150);
    for (name, c) in &table.columns {
        assert_eq!(**c, *again.columns[name], "{name}");
        let bytes = crate::preview::memory::base_bytes;
        assert!(bytes(&again.columns[name]) <= bytes(c), "{name}");
    }
    let mut good = Vec::new();
    write_file(&mut good, &table, &[], u64::MAX).unwrap();
    let read = |b: &[u8]| {
        let mut r = In::new(b, b.len() as u64, super::MAX_STR);
        match read_file(&mut r, 1 << 20) {
            // (made whatever its CRC-32, which another writer may get right)
            Kept::Table(t) => t.made(),
            _ => None,
        }
    };
    let mut made = 0;
    for i in 0..good.len() {
        assert!(read(&good[..i]).is_none_or(|t| i + 4 > good.len() && t.rows == 150));
        for flip in [0x01, 0x41, 0x80, 0xff] {
            let mut bad = good.clone();
            bad[i] ^= flip;
            if let Some(t) = read(&bad) {
                made += 1;
                for c in t.columns.values() {
                    assert_eq!(c.rows(), t.rows);
                    let values = c.values.cells().count();
                    assert!(c.codes.iter().all(|code| (*code as usize) < values));
                }
            }
        }
    }
    assert!(made > 0);
}

/// What a table adds up to is kept with its rows: the next session is told it, and counts nothing again.
#[test]
fn what_is_known_of_a_kept_table_is_kept_with_it() {
    let f = Fixture::new(CSV);
    f.kept();
    let mut s = Session::new();
    s.set_kept_folder(f.home());
    let p = json!({"path": f.dir.join("project/Shop.pbip"), "data_root": f.dir.join("data")});
    run(&mut s, "file.open", p);
    run(&mut s, "dax.evaluate", json!({"query": "EVALUATE A"}));
    let st = s.preview.lock();
    let (_, table) = &st.literal["a"];
    let id = table.as_ref().unwrap().columns["id"].derived.facts();
    let known = |agg| id.get(agg).map(|v| format!("{v:?}"));
    use crate::preview::{Agg, general::V};
    assert_eq!(known(Agg::Sum), Some(format!("{:?}", V::Num(10.0))));
    assert_eq!(known(Agg::Median), Some(format!("{:?}", V::Num(2.5))));
}

#[test]
fn nothing_is_written_in_the_project_nor_kept_by_a_server() {
    let f = Fixture::new(CSV);
    let project = files(&f.dir.join("project"));
    let mut s = Session::server(crate::ServerConfig::new(f.dir.path()).unwrap());
    s.set_kept_folder(f.home());
    s.kept_tables.always = true;
    s.execute(
        "file.open",
        &json!({"path": "project/Shop.pbip", "data_root": "data"}),
    )
    .unwrap();
    s.execute("dax.evaluate", &json!({"query": "EVALUATE A"}))
        .unwrap();
    drop(s);
    assert_eq!(f.kept_files(), Vec::<PathBuf>::new());
    f.kept();
    assert_eq!(files(&f.dir.join("project")), project);
}

#[cfg(unix)]
#[test]
fn only_the_user_may_read_the_files_and_a_folder_others_write_in_is_not_used() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new(CSV);
    f.kept();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&f.cache()) & 0o077, 0);
    let [file] = f.kept_files().try_into().unwrap();
    assert_eq!(mode(&file) & 0o077, 0);
    std::fs::set_permissions(f.cache(), std::fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(f.open().1, 1);
}

#[test]
fn a_fast_load_is_not_kept() {
    let second = Duration::from_secs(1);
    assert!(worth_it(8 * second, 50 << 20));
    assert!(!worth_it(second / 10, 0));
    assert!(!worth_it(second, 4 << 30));
}
