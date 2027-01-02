//! Commands that read the stored data whole, under a memory limit smaller than it (G506): a conversion to a project leaves
//! it on the disk, a redacted copy is refused before anything is read when it does not fit, storage statistics read it
//! as it comes.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::Session;
use crate::tempdir::TempDir;

/// A PBIX with a table `Stock`, of a file that is gone, and the table `Typed` of its own text; what `Stock` adds up to.
pub(crate) fn stock(dir: &Path, rows: u32) -> (Session, PathBuf, i64) {
    let csv = dir.join("stock.csv");
    let units: Vec<u32> = (1..=rows).map(|i| i.wrapping_mul(0x9E37_79B9)).collect();
    let text: String = units.iter().map(|n| format!("{n}\n")).collect();
    std::fs::write(&csv, format!("Units\n{text}")).unwrap();
    let path = dir.join("shop.pbix");
    let mut s = Session::new();
    let m = format!(
        "let Up = Table.PromoteHeaders(Csv.Document(File.Contents(\"{}\"))) in \
         Table.TransformColumnTypes(Up, {{{{\"Units\", Int64.Type}}}})",
        csv.display()
    );
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        ("table.import", json!({"name": "Typed", "csv": "Key\n1\n2\n"})),
        ("table.import", json!({"name": "Stock", "m": m, "data_root": dir})),
        ("report.new", json!({})),
        ("file.save_as", json!({"path": path})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    std::fs::remove_file(&csv).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    (s, path, units.iter().map(|n| i64::from(*n)).sum())
}

pub(crate) fn units(s: &mut Session) -> Result<serde_json::Value, String> {
    let q = json!({"query": "EVALUATE ROW(\"v\", SUM(Stock[Units]))"});
    let v = s.execute("dax.evaluate", &q)?;
    Ok(v["results"][0]["rows"][0]
        .as_array()
        .map_or_else(|| v["results"][0]["rows"][0]["[v]"].clone(), |r| r[0].clone()))
}

fn pool(limit: u64) -> &'static bicraft_mem::Pool {
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::default());
    pool.set_limit(Some(limit as usize));
    pool
}

fn part_len(s: &Session) -> u64 {
    let Some(crate::Source::Package { package, .. }) = &s.source else {
        panic!("no package");
    };
    package.get(bicraft_pbix::DATA_MODEL).unwrap().len()
}

fn run(s: &mut Session, id: &str, p: &Value) -> Value {
    s.execute(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

#[test]
fn a_conversion_to_a_project_does_not_hold_the_data() {
    let dir = TempDir::new("whole-convert");
    let (mut s, _, sum) = stock(&dir, 1_200_000);
    let size = part_len(&s);
    assert!(size > 4 << 20, "{size}");
    if bicraft_env::aside::is_in_memory(&dir) {
        return;
    }
    let spill = &crate::preview::memory::TEST_SPILL_DIR;
    spill.with(|d| *d.borrow_mut() = Some(dir.to_path_buf()));
    let small = pool(size - 1);
    s.preview.set_memory_pool(small);
    let to = dir.join("copy").join("Copy.pbip");
    let said = run(&mut s, "file.save_as", &json!({"path": to, "cache": true}));
    spill.with(|d| *d.borrow_mut() = None);
    assert_eq!(small.stats().refused, 0, "{said}");
    let mut copy = Session::new();
    run(&mut copy, "file.open", &json!({"path": to}));
    assert_eq!(units(&mut copy).unwrap(), json!(sum));
}

#[test]
fn a_redacted_copy_that_does_not_fit_is_refused_by_name() {
    let dir = TempDir::new("whole-redact");
    let (s, path, _) = stock(&dir, 400_000);
    let size = part_len(&s);
    let out = dir.join("redacted.pbix");
    let p = json!({"path": path, "out": out});
    let mut s = Session::new();
    let small = pool(size * 2 + 1);
    s.preview.set_memory_pool(small);
    let e = s.execute("file.redact", &p).unwrap_err();
    assert!(
        e.contains("the copy of its stored rows needs about") && e.contains("over the memory limit"),
        "{e}"
    );
    assert!(!out.exists());
    small.set_limit(Some(1 << 30));
    run(&mut s, "file.redact", &p);
    assert!(
        small.stats().peak as u64 > size * 2,
        "counted: {}",
        small.stats().peak
    );
    assert_eq!(small.stats().used, 0, "given back");
}

#[test]
fn the_statistics_of_a_project_are_the_same_with_little_memory() {
    let dir = TempDir::new("whole-statistics");
    let (mut s, _, _) = stock(&dir, 400_000);
    let to = dir.join("copy").join("Copy.pbip");
    run(&mut s, "file.save_as", &json!({"path": to, "cache": true}));
    let mut s = Session::new();
    run(&mut s, "file.open", &json!({"path": to}));
    let whole = run(&mut s, "model.storage_stats", &json!({}));
    assert_eq!(whole["streamed"], false);
    s.preview.set_memory_pool(pool(1 << 20));
    // (the blocks that hold them are read, which takes little: nothing is streamed any more)
    let little = run(&mut s, "model.storage_stats", &json!({}));
    assert_eq!(little, whole);
}

/// A table read back to be written again is counted before it is read: long texts take several times their dictionary.
#[test]
fn a_table_read_back_is_refused_before_it_is_read() {
    let dir = TempDir::new("whole-read-back");
    let path = dir.join("notes.pbix");
    let m = "let N = List.Numbers(1, 60000), T = List.Transform(N, each Text.Repeat(Text.From(_ * 7919) & \" \", 20)) \
             in Table.FromColumns({T}, type table [Note = text])";
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Notes"})),
        ("table.import", json!({"name": "Notes", "m": m})),
        ("report.new", json!({})),
        ("file.save_as", json!({"path": path})),
    ] {
        run(&mut s, id, &p);
    }
    let pkg = bicraft_opc::Package::open(&path).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    let limits = bicraft_pbix::DataModelLimits::default();
    let editor = bicraft_pbix::structural::DataModelEditor::open(&part.data, &limits).unwrap();
    let (rows, dictionary) = editor.stored_size("Notes", "Note").unwrap();
    assert_eq!(rows, 60_000);
    let values = editor.column_coded("Notes", "Note").unwrap();
    assert!(dictionary > 4 << 20, "{dictionary}");
    let write = |limit: usize| {
        let pool = pool(limit as u64);
        let at = crate::preview::store::StoredPart::of(part);
        let (memory, _) = crate::write_memory::WriteMemory::open(pool, part, &at).unwrap();
        let mut reading = memory.reading();
        let read = reading.column(&editor, "Notes", "Note", &Vec::new());
        (read, pool.stats().used)
    };
    let (read, used) = write(1 << 30);
    read.unwrap();
    assert!(used > values.heap_bytes(), "{used} of {}", values.heap_bytes());
    let e = write(dictionary * 3).0.unwrap_err();
    assert!(
        e.contains("'Notes'[Note]") && e.contains("over the memory limit"),
        "{e}"
    );
}

/// A calculated column of many different values is written in what one turn of its encoding takes, its files going to the disk
/// as each is made: some ninety bytes a value were asked for (G506).
#[test]
fn a_computed_column_is_counted_as_it_is_written() {
    use bicraft_pbix::structural::{NewColumnValues, StructuralData};
    use bicraft_vertipaq::{CellValue, CodedColumn};
    const ROWS: i64 = 1 << 20;
    let dir = TempDir::new("whole-computed-column");
    let path = dir.join("notes.pbix");
    let m = "let N = List.Numbers(1, 60000), T = List.Transform(N, each Text.Repeat(Text.From(_ * 7919) & \" \", 20)) \
             in Table.FromColumns({T}, type table [Note = text])";
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Notes"})),
        ("table.import", json!({"name": "Notes", "m": m})),
        ("report.new", json!({})),
        ("file.save_as", json!({"path": path})),
    ] {
        run(&mut s, id, &p);
    }
    let pkg = bicraft_opc::Package::open(&path).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    let values = CodedColumn::from_values((0..ROWS).map(|i| CellValue::Real(i as f64 / 7.0)).collect());
    let data = StructuralData {
        columns: vec![NewColumnValues {
            table: "Notes".into(),
            column: "Part".into(),
            values: values.unwrap(),
        }],
        ..StructuralData::default()
    };
    let model = s.model.clone().unwrap();
    // the least room beside what opening the part takes that holds the writing
    let fits = |room: usize| {
        let pool = pool(1 << 40);
        let at = crate::preview::store::StoredPart::of(part);
        let (memory, editor) = crate::write_memory::WriteMemory::open(pool, part, &at).unwrap();
        pool.set_limit(Some(memory.counted() + room));
        memory.encoding(&data, &[], &model, &editor, &[]).is_ok()
    };
    let (mut less, mut enough) = (0usize, 1 << 30);
    assert!(fits(enough));
    while enough - less > 1 << 16 {
        let half = (less + enough) / 2;
        if fits(half) { enough = half } else { less = half }
    }
    // (sixteen bytes a row are the segments being written)
    let each = enough as f64 / ROWS as f64;
    assert!((30.0..64.0).contains(&each), "{each} bytes a value");
}
