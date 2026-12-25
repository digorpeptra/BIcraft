//! The steps Power Query's windows write (group, merge, pivot, remove duplicates, split, fill, …)
//! over a SQLite file and a DuckDB file, whose rows BIcraft reads itself: what they give over the
//! rows imported (`testsupport/folding.rs`, which the live tests of the SQL connectors run on
//! servers). SQLite writes its file here; DuckDB wrote `windows.duckdb`
//! (`crates/duckdb/tests/fixtures/SOURCE.txt`).

use bicraft_data::SourceOptions;
use bicraft_data::m::navigate::{duckdb_connection, sqlite_connection};

#[path = "../../../testsupport/folding.rs"]
mod folding;
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

fn options(dir: &tempdir::TempDir) -> SourceOptions {
    SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    }
}

#[test]
fn over_a_sqlite_file() {
    let dir = tempdir::TempDir::new("windows-sqlite");
    let path = dir.join("windows.db");
    let con = rusqlite::Connection::open(&path).unwrap();
    let server = folding::Server {
        dialect: folding::Dialect::Sqlite,
        options: options(&dir),
        source: format!(
            "Odbc.DataSource(\"{}\", [HierarchicalNavigation = true])",
            sqlite_connection(path.to_str().unwrap())
        ),
        table: &|t| format!("Source{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]"),
        name: &|t| t.to_string(),
        run: &|statement| con.execute_batch(statement).unwrap(),
    };
    folding::create(&server);
    let failed = folding::dialogs(&server);
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

#[test]
fn over_a_duckdb_file() {
    let gz = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../duckdb/tests/fixtures/windows.duckdb.gz"),
    )
    .unwrap();
    let dir = tempdir::TempDir::new("windows-duckdb");
    let path = dir.join("windows.duckdb");
    // (`gzip -9 -n`: a 10-byte header, an 8-byte trailer)
    let bytes = miniz_oxide::inflate::decompress_to_vec(&gz[10..gz.len() - 8]).unwrap();
    std::fs::write(&path, bytes).unwrap();
    let failed = folding::dialogs(&folding::Server {
        dialect: folding::Dialect::DuckDb,
        options: options(&dir),
        source: format!(
            "Odbc.DataSource(\"{}\")",
            duckdb_connection(path.to_str().unwrap())
        ),
        table: &|t| format!("Source{{[Schema=\"main\",Item=\"{t}\"]}}[Data]"),
        name: &|t| t.to_string(),
        run: &|_| {},
    });
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

/// Writes the statements that make `windows.duckdb`, for DuckDB's shell, to the file
/// `BICRAFT_WINDOWS_SQL` names.
#[test]
fn the_statements_of_the_duckdb_file() {
    let Some(out) = std::env::var_os("BICRAFT_WINDOWS_SQL") else {
        return;
    };
    let sql = std::cell::RefCell::new(String::new());
    folding::create(&folding::Server {
        dialect: folding::Dialect::DuckDb,
        options: SourceOptions::default(),
        source: String::new(),
        table: &|t| t.to_string(),
        name: &|t| t.to_string(),
        run: &|statement| sql.borrow_mut().push_str(&format!("{statement};\n")),
    });
    std::fs::write(out, sql.into_inner()).unwrap();
}
