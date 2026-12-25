//! Dev aid: `model.refresh` of Power Query queries over large local files (G248), phase by phase.
//!
//! ```text
//! cargo run --release -p bicraft-data --example m_steps_bench -- ROWS DIR write
//! cargo run --release -p bicraft-engine --example refresh_bench -- DIR [RUNS] [QUERY…]
//! ```
//!
//! Each `DIR/QUERY.m` (every `.m` file of `DIR` when none is named) becomes the one table of a new
//! PBIX, whose table is then emptied; that file is refreshed `RUNS` times (3), its query run each time
//! (`new`), and the first of the refreshed files once more, over the same rows (`same`). Every run's
//! phases are printed (loading the rows, encoding them, writing and checking the file), its peak
//! memory, the size of the PBIX and the
//! hash of the column files written, so that two builds can be compared. The numbers are
//! indicative: they measure this machine in its current state.

use std::hash::{Hash as _, Hasher as _};
use std::path::Path;
use std::process::ExitCode;

use bicraft_engine::Session;
use serde_json::{Value, json};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("refresh_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let dir = Path::new(args.first().ok_or("usage: refresh_bench DIR [RUNS] [QUERY…]")?);
    let runs = match args.get(1) {
        None => 3,
        Some(n) => n.parse::<usize>().map_err(|_| format!("not a run count: {n}"))?,
    };
    let mut names: Vec<String> = args.iter().skip(2).cloned().collect();
    if names.is_empty() {
        let files = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        names = files
            .filter_map(|f| {
                f.ok()?
                    .file_name()
                    .to_str()?
                    .strip_suffix(".m")
                    .map(str::to_string)
            })
            .collect();
        names.sort();
    }
    for name in names {
        let file = dir.join(format!("{name}.m"));
        let m = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let pbix = dir.join(format!("{name}.pbix"));
        let mut s = Session::new();
        s.execute("model.new", &json!({"name": "Bench"}))?;
        // a local PostgreSQL server (`sources_gen`), its sign-in in the environment
        let connectors = match m.contains("PostgreSQL.Database") {
            true => json!(["postgresql"]),
            false => json!([]),
        };
        let first = dir.join(format!("{name}.empty.pbix"));
        let table = json!({"name": "Data", "m": m, "data_root": dir, "allow_connectors": connectors});
        s.execute("table.import", &table)?;
        // (a save runs no connector: the table is then empty until its first refresh)
        s.execute(
            "file.save_as",
            &json!({"path": first, "empty_tables": true, "overwrite": true}),
        )?;
        without_rows(&first)?;
        for (run, kind) in (0..runs).flat_map(|r| [(r, "new"), (r, "same")]) {
            if kind == "new" {
                std::fs::copy(&first, &pbix).map_err(|e| format!("{}: {e}", pbix.display()))?;
                s = Session::new();
                s.execute("file.open", &json!({"path": pbix, "data_root": dir}))?;
            } else if run > 0 {
                continue;
            }
            peak_from_here();
            let out = s.execute(
                "model.refresh",
                &json!({"full": true, "allow_connectors": connectors}),
            )?;
            let ms = |k: &str| out.pointer(k).and_then(Value::as_u64).unwrap_or(0);
            println!(
                "{name:<17} {kind:<4} {:>8} rows  load {:>6} ms  encode {:>6} ms  write {:>6} ms  total {:>6} ms  peak {:>5} MB  \
                 file {:>9} bytes  {:016x}",
                ms("/tables/0/rows"),
                ms("/phases_ms/load"),
                ms("/phases_ms/encode"),
                ms("/phases_ms/write_verify"),
                ms("/elapsed_ms"),
                peak_mb(),
                ms("/bytes"),
                stored(&pbix)?
            );
        }
    }
    Ok(())
}

/// Takes the rows of the table `Data` out of the file.
fn without_rows(pbix: &Path) -> Result<(), String> {
    use bicraft_pbix::structural::{ColumnValues, DataModelEditor, StructuralData, TableValues};
    let text = |e: bicraft_pbix::Error| e.to_string();
    let mut package = bicraft_opc::Package::open(pbix).map_err(|e| e.to_string())?;
    let part = package
        .get(bicraft_pbix::DATA_MODEL)
        .ok_or("the file has no DataModel")?;
    let limits = bicraft_pbix::DataModelLimits::default();
    let editor = DataModelEditor::open(&part.data, &limits).map_err(text)?;
    let model = editor.base().clone();
    let columns = model.tables.iter().find(|t| t.name == "Data");
    let columns = columns
        .iter()
        .flat_map(|t| &t.columns)
        .filter(|c| !c.is_row_number());
    let data = StructuralData {
        tables: vec![TableValues {
            name: "Data".into(),
            columns: columns
                .map(|c| ColumnValues {
                    name: c.name.clone(),
                    values: bicraft_vertipaq::CodedColumn::default(),
                })
                .collect(),
        }],
        ..StructuralData::default()
    };
    let bytes = editor.write_refreshed(&model, &data, &[], &["Data".into()], None);
    let name = part.name.clone();
    package.put_shared(&name, bytes.map_err(text)?);
    let file = std::fs::File::create(pbix).map_err(|e| e.to_string())?;
    package.write(file).map_err(|e| e.to_string())?;
    Ok(())
}

/// Counts the peak memory from here on, where the system lets a process ask for it (Linux).
fn peak_from_here() {
    let _ = std::fs::write("/proc/self/clear_refs", "5");
}

/// The peak memory of the process in MB, 0 where it is not known.
fn peak_mb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"));
    let kb = line.and_then(|l| l.trim().trim_end_matches("kB").trim().parse::<u64>().ok());
    kb.map_or(0, |kb| kb / 1024)
}

/// The shares the files are hashed by ([`stored`]).
const SHARES: usize = 5;

/// The hash of the tables' files the `DataModel` stores: not of the others, whose times, ids and
/// keys change at each refresh.
fn stored(pbix: &Path) -> Result<u64, String> {
    let package = bicraft_opc::Package::open(pbix).map_err(|e| e.to_string())?;
    let part = package
        .get(bicraft_pbix::DATA_MODEL)
        .ok_or("the file has no DataModel")?;
    let limits = bicraft_pbix::DataModelLimits::default();
    let others = [".sqlitedb", ".db.xml", "cryptkey.bin", "log"];
    let mut hash = 0u64;
    // a share of the files at a time: together they may be more than is read at once
    for share in 0..SHARES {
        let want = |f: &bicraft_abf::FileEntry| {
            let path = f.path.to_ascii_lowercase();
            (f.offset / bicraft_abf::PAGE_SIZE) % SHARES == share && !others.iter().any(|o| path.ends_with(o))
        };
        let files = bicraft_pbix::storage::read_part(part, &want, &limits).map_err(|e| e.to_string())?;
        for data in files.contents.values() {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            data.hash(&mut h);
            hash = hash.wrapping_add(h.finish());
        }
    }
    Ok(hash)
}
