//! Dev aid: `model.refresh` of Power Query queries over large local files (G248), phase by phase.
//!
//! ```text
//! cargo run --release -p bicraft-data --example m_steps_bench -- ROWS DIR write
//! cargo run --release -p bicraft-engine --example refresh_bench -- DIR [RUNS] [QUERY…]
//! ```
//!
//! Each `DIR/QUERY.m` (every `.m` file of `DIR` when none is named) becomes the one table of a new
//! PBIX, then the file is refreshed `RUNS` times (3), its query run again each time. Every run's
//! phases are printed (loading the rows, encoding them, writing and checking the file), and the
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
        s.execute("table.import", &json!({"name": "Data", "m": m, "data_root": dir}))?;
        s.execute("file.save_as", &json!({"path": pbix}))?;
        let mut s = Session::new();
        s.execute("file.open", &json!({"path": pbix, "data_root": dir}))?;
        for _ in 0..runs {
            let out = s.execute("model.refresh", &json!({"full": true}))?;
            let ms = |k: &str| out.pointer(k).and_then(Value::as_u64).unwrap_or(0);
            println!(
                "{name:<6} {:>8} rows  load {:>6} ms  encode {:>6} ms  write {:>6} ms  total {:>6} ms  {:016x}",
                ms("/tables/0/rows"),
                ms("/phases_ms/load"),
                ms("/phases_ms/encode"),
                ms("/phases_ms/write_verify"),
                ms("/elapsed_ms"),
                stored(&pbix)?
            );
        }
    }
    Ok(())
}

/// The hash of the tables' files the `DataModel` stores: not of the others, whose times, ids and
/// keys change at each refresh.
fn stored(pbix: &Path) -> Result<u64, String> {
    let package = bicraft_opc::Package::open(pbix).map_err(|e| e.to_string())?;
    let part = package
        .get(bicraft_pbix::DATA_MODEL)
        .ok_or("the file has no DataModel")?;
    let limits = bicraft_pbix::DataModelLimits::default();
    let others = [".sqlitedb", ".db.xml", "cryptkey.bin", "log"];
    let want = |f: &bicraft_abf::FileEntry| {
        let path = f.path.to_ascii_lowercase();
        !others.iter().any(|o| path.ends_with(o))
    };
    let files = bicraft_pbix::storage::read_part(part, &want, &limits).map_err(|e| e.to_string())?;
    let mut hash = 0u64;
    for data in files.contents.values() {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        data.hash(&mut h);
        hash = hash.wrapping_add(h.finish());
    }
    Ok(hash)
}
