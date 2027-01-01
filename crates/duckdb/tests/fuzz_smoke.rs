//! Fuzz smoke test: mutated DuckDB files and `.wal` files must give `Err` or rows, never a
//! panic, a hang or an unbounded allocation. Mirrors the `duckdb_database` and `duckdb_wal`
//! cargo-fuzz targets (docs/dev/checks.md, "The smoke tests").

use std::path::PathBuf;

use bicraft_duckdb::Database;

/// Committed fixtures (made by `fixtures/make.sql`), smallest first: the ones small enough for
/// the cargo-fuzz corpus, which between them hold every catalog construct, uncompressed,
/// constant, RLE and dictionary segments, overflow strings, (in `alp`, the largest) ALP and
/// ALPRD segments of FLOAT and DOUBLE with deletes, and (in `nested`) ENUM, INTERVAL, UUID,
/// TIMESTAMP_NS and the nested LIST, STRUCT, MAP, ARRAY and UNION columns over two row groups,
/// (in `bitpacking128`) 128-bit BitPacking, (in `chimp`) Chimp and Patas segments, and (in
/// `storage68`) storage version 68 with DictFSST strings in its three modes and Empty NULL masks,
/// (in `roaring`) Roaring NULL masks and BOOLEANs in every container kind, and (in `moretypes`)
/// TIME_NS, TIME WITH TIME ZONE, BIT and BIGNUM columns, alone and nested, and GEOMETRY
/// statistics, (in `geometry`) GEOMETRY columns as well-known binary and as coordinates, and (in
/// `storage69`) storage version 69, DuckDB 2.0's own.
const FIXTURES: &[&str] = &[
    "newer",
    "constant",
    "rle",
    "dictionary",
    "strings",
    "alp",
    "nested",
    "bitpacking128",
    "chimp",
    "storage68",
    "storage69",
    "roaring",
    "zstd",
    "moretypes",
    "geometry",
    "variant",
];

/// Fixtures written without a checkpoint, or with one DuckDB was stopped in: a database and the
/// `.wal` next to it.
const WAL_FIXTURES: &[&str] = &[
    "variant",
    "walalter",
    "walusing",
    "walcast",
    "walfield",
    "walschema",
    "walstruct",
    "moretypes",
    "geometry64",
    "wal",
    "cpheader",
    "cptruncate",
    "v2",
];

/// A fixture database, gunzipped.
fn fixture(name: &str) -> Vec<u8> {
    gunzip(&format!("{name}.duckdb.gz"))
}

/// A fixture file, gunzipped (`gzip -9 -n` writes a 10-byte header and an 8-byte trailer).
fn gunzip(file: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(file);
    let gz = std::fs::read(p).unwrap();
    miniz_oxide::inflate::decompress_to_vec(&gz[10..gz.len() - 8]).unwrap()
}

/// DuckDB's checksum (docs/formats/duckdb.md): 5381, XOR each 64-bit word times a constant.
fn checksum(data: &[u8]) -> u64 {
    data.as_chunks::<8>().0.iter().fold(5381u64, |h, w| {
        h ^ u64::from_le_bytes(*w).wrapping_mul(0xbf58_476d_1ce4_e5b9)
    })
}

/// The input with every header and block checksum made right again, so that mutations reach
/// the catalog and the column decoders instead of stopping at a checksum.
fn with_checksums(data: &[u8]) -> Vec<u8> {
    let mut d = data.to_vec();
    if d.len() < 3 * 4096 {
        return d;
    }
    for at in [0, 4096, 8192] {
        let sum = checksum(&d[at + 8..at + 4096]);
        d[at..at + 8].copy_from_slice(&sum.to_le_bytes());
    }
    let alloc = u64::from_le_bytes(d[4096 + 40..4096 + 48].try_into().unwrap());
    let alloc = if (16384..=262_144).contains(&alloc) && alloc.is_power_of_two() {
        alloc as usize
    } else {
        262_144
    };
    let mut start = 3 * 4096;
    while start + alloc <= d.len() {
        let sum = checksum(&d[start + 8..start + alloc]);
        d[start..start + 8].copy_from_slice(&sum.to_le_bytes());
        start += alloc;
    }
    d
}

/// Reads the input as it is and with its checksums made right. Shared logic with the fuzz
/// target.
fn exercise(data: &[u8]) {
    read_all(data);
    read_all(&with_checksums(data));
}

/// Opens the file and reads every readable column of every table and view.
fn read_all(data: &[u8]) {
    if let Ok(db) = Database::open(data.to_vec()) {
        read_database(&db);
    }
}

fn read_database(db: &Database) {
    let _ = db.header();
    let _ = db.schemas();
    for view in db.views() {
        let _ = db.view_table(view);
    }
    for table in db.tables() {
        let columns: Vec<usize> = (0..table.columns.len())
            .filter(|&i| table.columns[i].unsupported.is_none())
            .collect();
        if let Ok(rows) = db.rows(table, &columns) {
            for row in rows {
                if row.is_err() {
                    break;
                }
            }
        }
        if let Ok(groups) = db.groups(table, &columns) {
            for g in 0..groups.len() {
                if groups.read(g).is_err() {
                    break;
                }
            }
        }
    }
}

#[test]
fn duckdb_database() {
    let seeds: Vec<Vec<u8>> = FIXTURES.iter().map(|f| fixture(f)).collect();
    let dict: &[&[u8]] = &[
        b"DUCK",
        b"\x40\x00\x00\x00\x00\x00\x00\x00",
        b"\xff\xff",
        b"\x64\x00",
        b"\xc8\x00",
        b"\xff\xff\xff\xff\xff\xff\xff\xff",
        b"\x01\x00\x00\x00\x00\x00\x00\x01",
        b"\x80\x80\x80\x80\x80\x80\x80\x80\x01",
    ];
    smoke::run("duckdb_database", &seeds, dict, 15000, exercise);
}

/// DuckDB's checksum of a `.wal` entry: the block checksum, then a hash of the 1 to 7 bytes past
/// the last 64-bit word (docs/formats/duckdb.md).
fn wal_checksum(data: &[u8]) -> u64 {
    const M: u64 = 0xc6a4_a793_5bd1_e995;
    let rest = data.as_chunks::<8>().1;
    let mut sum = checksum(data);
    if !rest.is_empty() {
        let mut h = 0xe17a_1465u64 ^ (rest.len() as u64).wrapping_mul(M);
        for (i, &b) in rest.iter().enumerate() {
            h ^= u64::from(b) << (8 * i);
        }
        h = h.wrapping_mul(M);
        h ^= h >> 47;
        h = h.wrapping_mul(M);
        h ^= h >> 47;
        sum ^= h;
    }
    sum
}

/// The `.wal` with every entry's checksum made right again, so that mutations reach the entry
/// decoders: the version entry ends at the first `ff ff`, then each entry is a u64 size, a u64
/// checksum and its bytes.
fn wal_with_checksums(wal: &[u8]) -> Vec<u8> {
    let mut w = wal.to_vec();
    let Some(mut at) = w.windows(2).position(|p| p == [0xff, 0xff]).map(|p| p + 2) else {
        return w;
    };
    while at + 16 <= w.len() {
        let size = u64::from_le_bytes(w[at..at + 8].try_into().unwrap());
        let Some(end) = usize::try_from(size).ok().and_then(|s| (at + 16).checked_add(s)) else {
            break;
        };
        if end > w.len() {
            break;
        }
        let sum = wal_checksum(&w[at + 16..end]);
        w[at + 8..at + 16].copy_from_slice(&sum.to_le_bytes());
        at = end;
    }
    w
}

/// Input: frames `[wal, database]`. The database with its checksums made right, its `.wal`
/// replayed as it is and with its entry checksums made right, then every readable column of
/// every table read. Shared logic with the fuzz target.
fn exercise_wal(data: &[u8]) {
    let f = smoke::frames(data, 3);
    let database = with_checksums(f[2]);
    let logs = [
        (f[0].to_vec(), f[1].to_vec()),
        (wal_with_checksums(f[0]), wal_with_checksums(f[1])),
    ];
    for (wal, checkpoint) in logs {
        let Ok(mut db) = Database::open(database.clone()) else {
            return;
        };
        if db.replay_wal_with_checkpoint(&wal, &checkpoint).is_ok() {
            read_database(&db);
        }
    }
}

/// Frames a `.wal`, a `.wal.checkpoint` and their database as the `duckdb_wal` target reads them.
fn framed(wal: &[u8], checkpoint: &[u8], database: &[u8]) -> Vec<u8> {
    let mut out = (wal.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(wal);
    out.extend_from_slice(&(checkpoint.len() as u32).to_le_bytes());
    out.extend_from_slice(checkpoint);
    out.extend_from_slice(database);
    out
}

/// The `.wal.checkpoint` the reader tests build for cpheader and cptruncate (see `checkpoint_log`
/// in tests/reader.rs): the database's `.wal` version entry with the checkpoint count raised by
/// one, then cpsrc's framed entries from the `skip`th on.
fn checkpoint_log(wal: &[u8], skip: usize) -> Vec<u8> {
    let head = wal.windows(2).position(|w| w == [0xff, 0xff]).unwrap() + 2;
    let mut out = wal[..head].to_vec();
    out[head - 3] += 1;
    let src = gunzip("cpsrc.duckdb.wal.gz");
    let mut at = src.windows(2).position(|w| w == [0xff, 0xff]).unwrap() + 2;
    for _ in 0..skip {
        at += 16 + u64::from_le_bytes(src[at..at + 8].try_into().unwrap()) as usize;
    }
    out.extend_from_slice(&src[at..]);
    out
}

#[test]
fn duckdb_wal() {
    // each fixture's database, its .wal, and the .wal.checkpoint the reader tests build for the
    // checkpoints DuckDB was stopped in (none for the others)
    let logs: Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> = WAL_FIXTURES
        .iter()
        .map(|f| {
            let wal = gunzip(&format!("{f}.duckdb.wal.gz"));
            let checkpoint = match *f {
                "cpheader" => checkpoint_log(&wal, 0),
                "cptruncate" => checkpoint_log(&wal, 3),
                _ => Vec::new(),
            };
            (wal, checkpoint, fixture(f))
        })
        .collect();
    // the seeds replay: mutations start from logs that reach every entry decoder
    for (wal, checkpoint, database) in &logs {
        let mut db = Database::open(database.clone()).unwrap();
        db.replay_wal_with_checkpoint(wal, checkpoint)
            .unwrap_or_else(|e| assert!(e.to_string().contains("ALTER_INFO"), "{e}"));
    }
    let dict: &[&[u8]] = &[
        b"\xff\xff",
        b"\x64\x00",
        b"\x65\x00",
        b"\x66\x00",
        b"\x5a\x00",
        b"\x5b\x00",
        b"\x5c\x00",
        b"\x1a",
        b"\x1b",
        b"\x1c",
        b"\x1d",
        b"\x63",
        b"\x80\x80\x80\x80\x80\x80\x80\x80\x01",
        b"\xff\xff\xff\xff\xff\xff\xff\xff\x01",
    ];
    // the target's input, the database and its logs mutated together
    let seeds: Vec<Vec<u8>> = logs.iter().map(|(w, c, d)| framed(w, c, d)).collect();
    smoke::run("duckdb_wal", &seeds, dict, 3000, exercise_wal);
    // one log alone mutated, next to its own database, since most of a framed input is the
    // database (smoke only: no cargo-fuzz target, so no seeds to write; a reproducer is a log)
    if bicraft_env::var_os("BICRAFT_FUZZ_SEED_DIR").is_none() {
        for (name, (wal, checkpoint, database)) in WAL_FIXTURES.iter().zip(&logs) {
            if ["walschema", "walstruct", "wal"].contains(name) {
                smoke::run(
                    &format!("duckdb_wal_log_{name}"),
                    std::slice::from_ref(wal),
                    dict,
                    3000,
                    |w| exercise_wal(&framed(w, checkpoint, database)),
                );
            }
            if *name == "cpheader" {
                smoke::run(
                    "duckdb_wal_checkpoint_cpheader",
                    std::slice::from_ref(checkpoint),
                    dict,
                    3000,
                    |c| exercise_wal(&framed(wal, c, database)),
                );
            }
        }
    }
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
