//! Fuzz smoke test (M7.3): mutated `metadata.sqlitedb` images, and fixture rows edited at random,
//! must give `Err` or a model, never a panic, a hang or an unbounded allocation. Mirrors the
//! `metadata_sqlitedb` and `metadata_rows` cargo-fuzz targets (docs/dev/checks.md, "The smoke tests").

use bicraft_metadata::{
    MetaValue, MetadataTables, apply_model_at, build_model, read_sqlitedb, tables_from_sqlitedb,
};

const FIXTURE: &[u8] = include_bytes!("fixtures/synthetic_metadata.sqlitedb");

#[test]
fn metadata_sqlitedb() {
    let other = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../sqlite/tests/fixtures/as_metadata.db"),
    )
    .unwrap();
    let dict: &[&[u8]] = &[b"\x00", b"\x01", b"\xff\xff\xff\xff", b"Sales", b"Calendar"];
    smoke::run(
        "metadata_sqlitedb",
        &[FIXTURE.to_vec(), other],
        dict,
        6000,
        |data| {
            let _ = read_sqlitedb(data);
        },
    );
}

const TEXTS: &[&str] = &[
    "",
    "Sales",
    "Calendar",
    "Date",
    "Amount",
    "x",
    "[",
    "'",
    "\u{0}",
    "Sales[Amount]",
];
const INTS: &[i64] = &[
    0,
    1,
    2,
    3,
    4,
    -1,
    6,
    8,
    9,
    10,
    17,
    19,
    1567,
    i64::MAX,
    i64::MIN,
    1 << 32,
];

/// Applies a byte script to the fixture rows: each 6-byte op picks a table, row and column, then
/// sets a value, nulls it, removes or duplicates the row. Shared with the `metadata_rows` target.
fn apply_script(base: &MetadataTables, script: &[u8]) -> MetadataTables {
    let mut t = base.clone();
    let names: Vec<String> = base.table_names().map(str::to_string).collect();
    for op in script.chunks(6).take(256) {
        let at = |i: usize| op.get(i).copied().unwrap_or(0) as usize;
        let name = &names[at(1) % names.len()];
        let mut rows = t.rows(name).to_vec();
        if rows.is_empty() {
            continue;
        }
        let r = at(2) % rows.len();
        let col = rows[r].keys().nth(at(3) % rows[r].len().max(1)).cloned();
        let value = match at(0) % 7 {
            0 => Some(MetaValue::Integer(INTS[at(4) % INTS.len()])),
            1 => Some(MetaValue::Text(TEXTS[at(4) % TEXTS.len()].to_string())),
            2 => Some(MetaValue::Null),
            3 => Some(MetaValue::Real([f64::NAN, -0.0, 1e300, 0.5][at(4) % 4])),
            4 => Some(MetaValue::Blob(vec![at(4) as u8; at(5) % 9])),
            5 => {
                rows.remove(r);
                None
            }
            _ => {
                let copy = rows[r].clone();
                rows.push(copy);
                None
            }
        };
        if let (Some(v), Some(c)) = (value, col) {
            rows[r].insert(c, v);
        }
        t.insert_table(name.clone(), rows);
    }
    t
}

#[test]
fn metadata_rows() {
    let base = tables_from_sqlitedb(FIXTURE).unwrap();
    let seeds = vec![vec![2, 0, 0, 0, 0, 0], vec![0, 5, 1, 3, 2, 0, 1, 3, 0, 2, 1, 0]];
    smoke::run("metadata_rows", &seeds, &[], 6000, |script| {
        let tables = apply_script(&base, script);
        if let Ok(model) = build_model(&tables) {
            let _ = apply_model_at(&tables, &model, 134_000_000_000_000_000);
        }
    });
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
