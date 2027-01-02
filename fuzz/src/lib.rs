//! What each cargo-fuzz target does with its input. The stable-Rust smoke tests
//! (`crates/*/tests/fuzz_smoke.rs`) run the same logic and the same input encodings, so a
//! reproducer found here replays there with `BICRAFT_FUZZ_REPLAY=<file>` (see docs/dev/checks.md, "The cargo-fuzz
//! targets").
//!
//! Every function must return normally for every input: a panic, a timeout or an out-of-memory
//! is a finding.

use std::sync::OnceLock;

use bicraft_opc::{Package, Part};
use serde_json::Value;

// ------------------------------------------------------------------------------------------------
// Input encodings

/// Splits `data` into `n` frames; all but the last carry a u32 LE length prefix (clamped to
/// what is left).
pub fn frames(data: &[u8], n: usize) -> Vec<&[u8]> {
    let mut out = Vec::with_capacity(n);
    let mut rest = data;
    for _ in 1..n {
        let (len, tail) = match rest.split_first_chunk::<4>() {
            Some((l, t)) => (u32::from_le_bytes(*l) as usize, t),
            None => (0, &[][..]),
        };
        let len = len.min(tail.len());
        out.push(&tail[..len]);
        rest = &tail[len..];
    }
    out.push(rest);
    out
}

/// Documents as `[u16 LE name length][name][u32 LE data length][data]`, repeated (lengths
/// clamped, at most 4096 documents).
pub fn docs(mut data: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    while !data.is_empty() && out.len() < 4096 {
        let (n, rest) = match data.split_first_chunk::<2>() {
            Some((l, t)) => (usize::from(u16::from_le_bytes(*l)), t),
            None => (0, &[][..]),
        };
        let n = n.min(rest.len());
        let name = String::from_utf8_lossy(&rest[..n]).into_owned();
        let rest = &rest[n..];
        let (m, rest) = match rest.split_first_chunk::<4>() {
            Some((l, t)) => (u32::from_le_bytes(*l) as usize, t),
            None => (0, &[][..]),
        };
        let m = m.min(rest.len());
        out.push((name, rest[..m].to_vec()));
        data = &rest[m..];
    }
    out
}

// ------------------------------------------------------------------------------------------------
// L0

pub fn opc_package(data: &[u8]) {
    if let Ok(pkg) = Package::read_bytes(data) {
        for part in &pkg.parts {
            let _ = bicraft_opc::decode_text(&part.name, &part.data);
        }
        let _ = pkg.to_bytes();
    }
}

pub fn opc_text(data: &[u8]) {
    if let Ok((text, enc)) = bicraft_opc::decode_text("part", data) {
        let again = bicraft_opc::encode_text(&text, enc);
        assert_eq!(
            bicraft_opc::decode_text("part", &again).ok().map(|t| t.0),
            Some(text)
        );
    }
}

/// Output cap for one fuzzed stream (the expected length comes from the input).
pub const MAX_STREAM: usize = 1 << 22;
/// Output cap for one fuzzed `DataModel` part.
pub const MAX_DATAMODEL: usize = 1 << 24;

/// Input: u32 LE expected length (capped at [`MAX_STREAM`]), then the XPress9 stream.
pub fn xpress9_decompress(data: &[u8]) {
    let Some((len, stream)) = data.split_first_chunk::<4>() else {
        return;
    };
    let expected = (u32::from_le_bytes(*len) as usize).min(MAX_STREAM);
    if let Ok(out) = bicraft_xpress9::decompress(stream, expected) {
        assert_eq!(out.len(), expected);
    }
}

pub fn xpress9_datamodel(data: &[u8]) {
    let _ = bicraft_xpress9::inspect_datamodel(data);
    let _ = bicraft_xpress9::datamodel::detect_layout(data);
    if let Ok(out) = bicraft_xpress9::decompress_datamodel(data, MAX_DATAMODEL) {
        assert!(out.len() <= MAX_DATAMODEL);
    }
    // read by ranges, as a file is opened
    if let Ok(ranged) = bicraft_xpress9::RangedDataModel::new(data)
        && ranged.len() <= MAX_DATAMODEL
        && let Ok(all) = ranged.read(0..ranged.len())
    {
        let whole = bicraft_xpress9::decompress_datamodel(data, MAX_DATAMODEL);
        assert!(whole == Ok(all), "a range is not the bytes decoded whole");
    }
}

#[path = "../../testsupport/xpress9_blocks.rs"]
pub mod blocks;

/// A `DataModel` part whose blocks have headers that pass their CRC-32, whatever they say.
pub fn xpress9_blocks(data: &[u8]) {
    blocks::exercise(data);
}

#[path = "../../testsupport/waiting_columns.rs"]
pub mod waiting;

/// Chunks of rows of a column an import keeps to be numbered later.
pub fn waiting_columns(data: &[u8]) {
    waiting::exercise(data);
}

/// Plain LZ77 (Excel's xpress8): `bicraft_xpress8::fuzz` (chunked, then a single block).
pub fn xpress8_decompress(data: &[u8]) {
    bicraft_xpress8::fuzz(data);
}

/// A Parquet file: `bicraft_parquet::fuzz` (`read` with small caps).
pub fn parquet_read(data: &[u8]) {
    bicraft_parquet::fuzz(data);
}

/// An Access database: `bicraft_access::fuzz` (every table read with small caps).
pub fn access_read(data: &[u8]) {
    bicraft_access::fuzz(data);
}

/// An R workspace or `.rds` file: `bicraft_rdata::fuzz` (4 MiB decompressed, 10,000 rows, 64
/// levels deep).
pub fn rdata_read(data: &[u8]) {
    bicraft_rdata::fuzz(data);
}

/// A Power Pivot workbook or bare backup: `bicraft_powerpivot::fuzz` (small caps).
pub fn powerpivot_workbook(data: &[u8]) {
    bicraft_powerpivot::fuzz(data);
}

pub fn abf_parse(data: &[u8]) {
    let Ok(abf) = bicraft_abf::Abf::parse(data) else {
        return;
    };
    let _ = abf.header();
    let _ = abf.backup_log();
    let _ = abf.summary();
    let _ = abf.metadata_sqlitedb();
    for entry in abf.files() {
        let _ = abf.data(entry);
        let _ = abf.entry(&entry.path);
    }
    if let Ok(writer) = abf.to_writer()
        && let Ok(bytes) = writer.finish()
    {
        let again = bicraft_abf::Abf::parse(&bytes).expect("a re-packed backup parses");
        assert_eq!(again.files().len(), abf.files().len());
    }
}

pub fn sqlite_database(data: &[u8]) {
    let Ok(db) = bicraft_sqlite::Database::from_bytes(data) else {
        return;
    };
    let _ = db.header();
    let _ = db.schema();
    let names: Vec<String> = std::iter::once("sqlite_master".to_string())
        .chain(db.tables().iter().map(|t| t.name.clone()))
        .collect();
    for name in &names {
        let _ = db.column_names(name);
        if let Ok(rows) = db.rows(name) {
            for row in rows {
                if row.is_err() {
                    break;
                }
            }
        }
        if let Ok(Some(blocks)) = db.blocks(name) {
            for b in 0..blocks.len() {
                if blocks.read(b, |_| true).is_err() {
                    break;
                }
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------
// DuckDB

/// DuckDB's checksum: 5381, XOR each little-endian 64-bit word times a constant.
fn duckdb_checksum(data: &[u8]) -> u64 {
    data.as_chunks::<8>().0.iter().fold(5381u64, |h, w| {
        h ^ u64::from_le_bytes(*w).wrapping_mul(0xbf58_476d_1ce4_e5b9)
    })
}

/// The input with every header and block checksum made right again, so that mutations reach
/// the catalog and the column decoders.
fn duckdb_with_checksums(data: &[u8]) -> Vec<u8> {
    let mut d = data.to_vec();
    if d.len() < 3 * 4096 {
        return d;
    }
    for at in [0, 4096, 8192] {
        let sum = duckdb_checksum(&d[at + 8..at + 4096]);
        d[at..at + 8].copy_from_slice(&sum.to_le_bytes());
    }
    let mut alloc = [0u8; 8];
    alloc.copy_from_slice(&d[4096 + 40..4096 + 48]);
    let alloc = u64::from_le_bytes(alloc);
    let alloc = if (16384..=262_144).contains(&alloc) && alloc.is_power_of_two() {
        alloc as usize
    } else {
        262_144
    };
    let mut start = 3 * 4096;
    while start + alloc <= d.len() {
        let sum = duckdb_checksum(&d[start + 8..start + alloc]);
        d[start..start + 8].copy_from_slice(&sum.to_le_bytes());
        start += alloc;
    }
    d
}

fn duckdb_read_all(data: &[u8]) {
    if let Ok(db) = bicraft_duckdb::Database::open(data.to_vec()) {
        duckdb_read_database(&db);
    }
}

fn duckdb_read_database(db: &bicraft_duckdb::Database) {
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

/// A DuckDB file, as it is and with its checksums made right: the catalog, every view's table
/// and every readable column of every table.
pub fn duckdb_database(data: &[u8]) {
    duckdb_read_all(data);
    duckdb_read_all(&duckdb_with_checksums(data));
}

/// DuckDB's checksum of a `.wal` entry: the block checksum, then a hash of the 1 to 7 bytes past
/// the last 64-bit word (docs/formats/duckdb.md).
fn duckdb_wal_checksum(data: &[u8]) -> u64 {
    const M: u64 = 0xc6a4_a793_5bd1_e995;
    let rest = data.as_chunks::<8>().1;
    let mut sum = duckdb_checksum(data);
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
pub fn duckdb_wal_with_checksums(wal: &[u8]) -> Vec<u8> {
    let mut w = wal.to_vec();
    let Some(mut at) = w.windows(2).position(|p| p == [0xff, 0xff]).map(|p| p + 2) else {
        return w;
    };
    while at + 16 <= w.len() {
        let mut size = [0u8; 8];
        size.copy_from_slice(&w[at..at + 8]);
        let size = u64::from_le_bytes(size);
        let Some(end) = usize::try_from(size).ok().and_then(|s| (at + 16).checked_add(s)) else {
            break;
        };
        if end > w.len() {
            break;
        }
        let sum = duckdb_wal_checksum(&w[at + 16..end]);
        w[at + 8..at + 16].copy_from_slice(&sum.to_le_bytes());
        at = end;
    }
    w
}

/// Input: frames `[wal, checkpoint wal, database]`. The database with its checksums made right,
/// its `.wal` and `.wal.checkpoint` replayed as they are and with their entry checksums made
/// right, then every readable column of every table read.
pub fn duckdb_wal(data: &[u8]) {
    let f = frames(data, 3);
    let database = duckdb_with_checksums(f[2]);
    let logs = [
        (f[0].to_vec(), f[1].to_vec()),
        (duckdb_wal_with_checksums(f[0]), duckdb_wal_with_checksums(f[1])),
    ];
    for (wal, checkpoint) in logs {
        let Ok(mut db) = bicraft_duckdb::Database::open(database.clone()) else {
            return;
        };
        if db.replay_wal_with_checkpoint(&wal, &checkpoint).is_ok() {
            duckdb_read_database(&db);
        }
    }
}

// ------------------------------------------------------------------------------------------------
// VertiPaq

use bicraft_vertipaq::{ColumnEncoding, Limits, LogicalType, StorageType};

/// Row cap for fuzzed columns (the default 2^26 is bounded but too slow for a fuzz loop).
pub const VERTIPAQ_LIMITS: Limits = Limits {
    max_rows: 1 << 16,
    ..Limits::DEFAULT
};

pub fn vertipaq_idfmeta(data: &[u8]) {
    if let Ok(meta) = bicraft_vertipaq::parse_idfmeta(data) {
        let _ = meta.to_bytes();
    }
}

/// Input: frames `[idfmeta, idf]`.
pub fn vertipaq_idf(data: &[u8]) {
    let f = frames(data, 2);
    if let Ok(meta) = bicraft_vertipaq::parse_idfmeta(f[0]) {
        let _ = bicraft_vertipaq::split_idf(f[1], &meta);
        if let Ok(ids) = bicraft_vertipaq::decode_data_ids(f[1], &meta, &VERTIPAQ_LIMITS) {
            assert!(ids.len() as u64 <= VERTIPAQ_LIMITS.max_rows);
        }
    }
}

pub fn vertipaq_dictionary(data: &[u8]) {
    let _ = bicraft_vertipaq::parse_dictionary(data);
}

pub fn vertipaq_hidx(data: &[u8]) {
    let _ = bicraft_vertipaq::parse_hash_index(data);
}

/// The encoding a `vertipaq_column` input asks for (the first byte of its first frame).
pub fn vertipaq_encoding(selector: u8) -> ColumnEncoding {
    let e = match selector % 8 {
        0 => ColumnEncoding::hash(StorageType::Long),
        1 => ColumnEncoding::hash(StorageType::Real),
        2 => ColumnEncoding::hash(StorageType::String),
        3 => ColumnEncoding::value(-3, 1.0, StorageType::Long),
        4 => ColumnEncoding::value(-2, 4.0, StorageType::Real),
        5 => ColumnEncoding::raw(),
        6 => ColumnEncoding::value(-2, 0.0001, StorageType::Long),
        _ => ColumnEncoding::value(i64::MAX - 5, 0.1, StorageType::Long),
    };
    let codes = [0, 2, 6, 8, 9, 10, 11, 17];
    e.with_logical_type(LogicalType::from_code(codes[usize::from(selector >> 5)]))
}

/// Input: frames `[selector, idfmeta, dictionary, idf]`.
pub fn vertipaq_column(data: &[u8]) {
    let f = frames(data, 4);
    let selector = f[0].first().copied().unwrap_or(0);
    let dict = (!f[2].is_empty()).then_some(f[2]);
    let encoding = vertipaq_encoding(selector);
    if let Ok(cells) =
        bicraft_vertipaq::decode_column_with_limits(f[3], f[1], dict, encoding, &VERTIPAQ_LIMITS)
    {
        assert!(cells.len() as u64 <= VERTIPAQ_LIMITS.max_rows);
    }
}

// ------------------------------------------------------------------------------------------------
// L3

pub fn metadata_sqlitedb(data: &[u8]) {
    let _ = bicraft_metadata::read_sqlitedb(data);
}

const METADATA_FIXTURE: &[u8] =
    include_bytes!("../../crates/metadata/tests/fixtures/synthetic_metadata.sqlitedb");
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

fn metadata_base() -> &'static bicraft_metadata::MetadataTables {
    static BASE: OnceLock<bicraft_metadata::MetadataTables> = OnceLock::new();
    BASE.get_or_init(|| bicraft_metadata::tables_from_sqlitedb(METADATA_FIXTURE).unwrap_or_default())
}

/// Applies a byte script to the fixture rows: each 6-byte op picks a table, row and column, then
/// sets a value, nulls it, removes or duplicates the row.
pub fn metadata_apply_script(
    base: &bicraft_metadata::MetadataTables,
    script: &[u8],
) -> bicraft_metadata::MetadataTables {
    use bicraft_metadata::MetaValue;
    let mut t = base.clone();
    let names: Vec<String> = base.table_names().map(str::to_string).collect();
    if names.is_empty() {
        return t;
    }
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

pub fn metadata_rows(script: &[u8]) {
    let tables = metadata_apply_script(metadata_base(), script);
    if let Ok(model) = bicraft_metadata::build_model(&tables) {
        let _ = bicraft_metadata::apply_model_at(&tables, &model, 134_000_000_000_000_000);
    }
}

pub fn tmsl_read(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    if let Ok(model) = bicraft_tmsl::read(&text) {
        let written = bicraft_tmsl::write(&model);
        if let Err(e) = bicraft_tmsl::read(&written) {
            panic!("written model must read back: {e}");
        }
    }
}

/// Input: documents (see [`docs`]), decoded as UTF-8 (lossy).
pub fn tmdl_read(data: &[u8]) {
    let docs: Vec<(String, String)> = docs(data)
        .into_iter()
        .map(|(n, d)| (n, String::from_utf8_lossy(&d).into_owned()))
        .collect();
    for (file, text) in &docs {
        let _ = bicraft_tmdl::parse(file, text);
    }
    if let Ok(model) = bicraft_tmdl::read_documents(&docs) {
        let written = bicraft_tmdl::write_documents(&model);
        if let Err(e) = bicraft_tmdl::read_documents(&written) {
            panic!("written model must read back: {e}");
        }
    }
}

/// Three frames `[base, ours, theirs]` as lossy UTF-8 text.
fn three_texts(data: &[u8]) -> [String; 3] {
    let parts = frames(data, 3);
    let text = |i: usize| String::from_utf8_lossy(parts.get(i).copied().unwrap_or_default()).into_owned();
    [text(0), text(1), text(2)]
}

pub fn tmdl_merge(data: &[u8]) {
    let [b, o, t] = three_texts(data);
    let readable = [&b, &o, &t]
        .iter()
        .all(|t| bicraft_tmdl::parse("x.tmdl", t).is_ok());
    if let Ok(m) = bicraft_tmdl::merge("x.tmdl", &b, &o, &t)
        && readable
    {
        for text in [m.ours(), m.theirs()] {
            if let Err(e) = bicraft_tmdl::parse("x.tmdl", text) {
                panic!("a merge must parse: {e}");
            }
        }
    }
}

pub fn json_merge(data: &[u8]) {
    let [b, o, t] = three_texts(data);
    let valid = [&b, &o, &t]
        .iter()
        .all(|t| serde_json::from_str::<Value>(t).is_ok());
    let Ok(m) = bicraft_diff::merge::merge_json(&b, &o, &t) else {
        return;
    };
    if !valid {
        return;
    }
    let read = |what: &str, text: &str| -> Value {
        serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .unwrap_or_else(|e| panic!("{what} must be JSON: {e}"))
    };
    let (ours, theirs) = (read("a merge", &m.text), read("theirs' way", m.theirs()));
    if !m.conflicts.is_empty() {
        assert_eq!(read("ours' part", &one_part(m.marked(), false)), ours);
        assert_eq!(read("theirs' part", &one_part(m.marked(), true)), theirs);
    }
}

/// A file with git's conflict markers, with ours' part, or theirs', of every conflict.
fn one_part(marked: &str, theirs: bool) -> String {
    use bicraft_diff::merge::{MARKER_OURS, MARKER_SPLIT, MARKER_THEIRS};
    let (mut out, mut part) = (String::new(), None);
    for l in marked.lines() {
        match l {
            MARKER_OURS => part = Some(false),
            MARKER_SPLIT => part = Some(true),
            MARKER_THEIRS => part = None,
            _ if part.is_none_or(|p| p == theirs) => {
                out.push_str(l);
                out.push('\n');
            }
            _ => {}
        }
    }
    out
}

/// Input: documents (see [`docs`]), paths relative to the report root.
pub fn pbir_read(data: &[u8]) {
    let docs = docs(data);
    let _ = bicraft_pbir::validate_documents(&docs);
    if let Ok(report) = bicraft_pbir::read_documents(&docs) {
        let _ = bicraft_pbir::check_names(&report);
        let written = bicraft_pbir::write_documents(&report);
        if let Err(e) = bicraft_pbir::read_documents(&written) {
            panic!("written report must read back: {e}");
        }
    }
}

pub fn layout_read(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let _ = bicraft_layout::read_layout(&text);
    let _ = bicraft_layout::read_layout_with_summary(&text);
}

// ------------------------------------------------------------------------------------------------
// L4

fn pbix_exercise(pkg: &Package) {
    let _ = bicraft_pbix::inventory(pkg);
    let _ = bicraft_pbix::read_model(pkg);
    let _ = bicraft_pbix::read_report(pkg);
}

pub fn pbix_package(data: &[u8]) {
    if let Ok(pkg) = Package::read_bytes(data) {
        pbix_exercise(&pkg);
    }
}

/// Input: documents (see [`docs`]) used as package parts, bypassing the ZIP CRC check.
pub fn pbix_parts(data: &[u8]) {
    let pkg = Package {
        parts: docs(data)
            .into_iter()
            .map(|(name, data)| Part::new(name, data, true))
            .collect(),
    };
    pbix_exercise(&pkg);
}

/// Input: a `.pbiviz` archive (the reader of `visual.import_custom`).
pub fn pbiviz_read(data: &[u8]) {
    let _ = bicraft_pbix::pbiviz::read_pbiviz(data);
}

#[path = "../../testsupport/redact_files.rs"]
pub mod redact;

/// `file.redact` on a damaged model.bim, template or project: the first frame picks the piece
/// damaged, the second is its bytes (as `crates/engine/tests/fuzz_smoke.rs`).
pub fn redact_files(data: &[u8]) {
    let f = frames(data, 2);
    if let (Some(pick), Some(body)) = (f.first(), f.get(1)) {
        redact::exercise(pick.first().copied().unwrap_or(0), body, &scratch(false));
    }
}

#[path = "../../testsupport/macro_files.rs"]
pub mod macros;

/// A macro file, played on a small report and undone (as `crates/engine/tests/fuzz_smoke.rs`).
pub fn macro_files(data: &[u8]) {
    thread_local! {
        static REPORT: std::cell::RefCell<bicraft_engine::Session> = std::cell::RefCell::new(macros::report());
    }
    REPORT.with_borrow_mut(|s| macros::exercise(data, s));
}

/// The engine's readers of `file.open` (M11.36): the first frame picks the reader, the second
/// is the file, the third a Dataflow's M document or a CDM manifest's schema documents (as `crates/engine/tests/fuzz_smoke.rs`).
pub fn import_readers(data: &[u8]) {
    use bicraft_engine::readers::{Kind, read_bytes};
    let f = frames(data, 3);
    let (Some(pick), Some(body), Some(doc)) = (f.first(), f.get(1), f.get(2)) else {
        return;
    };
    if pick.first().is_some_and(|p| p % 7 == 6) {
        let _ = bicraft_engine::readers::read_manifest_bytes("fuzz", body, doc);
        return;
    }
    let kind = match pick.first().copied().unwrap_or(0) % 7 {
        0 => Kind::Vpax,
        1 => Kind::Pbids,
        2 => Kind::M,
        3 => Kind::Pqt,
        4 => Kind::Cdm,
        _ => Kind::Dataflow,
    };
    let _ = read_bytes(kind, "fuzz", body, Some(doc));
}

// ------------------------------------------------------------------------------------------------
// DAX

const KINDS: [bicraft_dax::ExprKind; 5] = [
    bicraft_dax::ExprKind::Expression,
    bicraft_dax::ExprKind::Measure,
    bicraft_dax::ExprKind::CalculatedColumn,
    bicraft_dax::ExprKind::CalculatedTable,
    bicraft_dax::ExprKind::RowFilter,
];

/// The DAX oracle's synthetic model (crates/dax/tests/oracle/model.bim).
fn dax_model() -> &'static bicraft_model::SemanticModel {
    static MODEL: OnceLock<bicraft_model::SemanticModel> = OnceLock::new();
    MODEL.get_or_init(|| {
        bicraft_tmsl::read(include_str!("../../crates/dax/tests/oracle/model.bim")).unwrap_or_default()
    })
}

pub fn dax_expression(data: &[u8]) {
    use bicraft_dax::Context;
    let text = String::from_utf8_lossy(data);
    let _ = bicraft_dax::parse_expression(&text);
    let _ = bicraft_dax::validate(&text, &Context::default());
    let ctx = Context {
        model: Some(dax_model()),
        table: Some("Sales"),
    };
    let _ = bicraft_dax::validate_as(&text, &ctx, KINDS[data.len() % KINDS.len()]);
}

pub fn dax_query(data: &[u8]) {
    use bicraft_dax::Context;
    let text = String::from_utf8_lossy(data);
    let _ = bicraft_dax::parse_query(&text);
    let _ = bicraft_dax::validate_query(&text, &Context::default());
    let ctx = Context {
        model: Some(dax_model()),
        table: None,
    };
    let _ = bicraft_dax::validate_query(&text, &ctx);
}

// ------------------------------------------------------------------------------------------------
// MCP

/// Substrings (ASCII case-insensitive, in any decoded JSON key or string) that mark a message
/// able to reach the file system; such messages are dropped so fuzzing never writes files.
const FS_WORDS: &[&str] = &["open", "inspect", "save", "project", "file", "path", "dir"];

pub fn touches_fs(v: &Value) -> bool {
    let bad = |s: &str| {
        let s = s.to_ascii_lowercase();
        FS_WORDS.iter().any(|w| s.contains(w))
    };
    match v {
        Value::String(s) => bad(s),
        Value::Array(a) => a.iter().any(touches_fs),
        Value::Object(o) => o.iter().any(|(k, v)| bad(k) || touches_fs(v)),
        _ => false,
    }
}

/// Input: one JSON-RPC message per line, on a fresh server (at most 64 lines).
pub fn mcp_handle(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let mut server = bicraft_mcp::Server::new();
    for line in text.split('\n').take(64) {
        if let Ok(v) = serde_json::from_str::<Value>(line.trim())
            && touches_fs(&v)
        {
            continue;
        }
        if let Some(reply) = bicraft_mcp::handle(&mut server, line) {
            assert!(
                serde_json::from_str::<Value>(&reply).is_ok(),
                "reply is JSON: {reply}"
            );
        }
    }
}

/// Every token of a TDS token stream (rows decoded against their columns).
pub fn tds_tokens(data: &[u8]) {
    let mut t = bicraft_sqlserver::token::Tokens::new(data, 1 << 20);
    for _ in 0..100_000 {
        match t.next_token() {
            Ok(Some(_)) => {}
            _ => break,
        }
    }
}

/// PostgreSQL backend messages: each framed and parsed until the end or an error, every `DataRow`
/// decoded against the last row description in both formats, SASL messages through a SCRAM
/// exchange, every message also parsed as a Vertica server's (as
/// `crates/postgres/tests/fuzz_smoke.rs`).
pub fn pg_messages(data: &[u8]) {
    use bicraft_postgres::proto::{Auth, Backend, read_message};
    let mut rd = data;
    let mut fields = Vec::new();
    for _ in 0..10_000 {
        let Ok(m) = read_message(&mut rd, 1 << 20) else {
            break;
        };
        let _ = Backend::parse_vertica(&m, false);
        let _ = Backend::parse_vertica(&m, true);
        match Backend::parse(&m) {
            Ok(Backend::RowDescription(f)) => fields = f,
            Ok(Backend::DataRow(values)) => {
                for (v, f) in values.iter().zip(&fields) {
                    if let Some(b) = v {
                        let _ = bicraft_postgres::types::decode(f.type_oid, 0, b);
                        let _ = bicraft_postgres::types::decode(f.type_oid, 1, b);
                    }
                }
            }
            Ok(Backend::Auth(Auth::SaslContinue(d))) => {
                let mut s = bicraft_postgres::auth::Scram::with_nonce("abc");
                let _ = s.client_final(&d, "pw");
                let _ = s.verify(&d);
            }
            _ => {}
        }
    }
}

/// MySQL server packets: each framed (sequence ids from the first) and read as a handshake (the
/// first), an error, an answer to `COM_STMT_PREPARE`, a column definition, and a text row and a
/// binary row of the columns read so far, whose values go through every decoder (as
/// `crates/mysql/tests/fuzz_smoke.rs`).
pub fn mysql_packets(data: &[u8]) {
    use bicraft_data::connect::RemoteType;
    use bicraft_mysql::proto::{
        parse_binary_row, parse_column, parse_err, parse_handshake, parse_prepared, parse_row, read_packet,
        status,
    };
    use bicraft_mysql::types::{self, Kind, ReadOptions};
    const KINDS: &[Kind] = &[
        Kind::TinyLogical,
        Kind::Bit1,
        Kind::BitInt,
        Kind::BitWide,
        Kind::Int(RemoteType::Int64),
        Kind::BigUnsigned,
        Kind::Single,
        Kind::Double,
        Kind::Decimal,
        Kind::Date,
        Kind::DateTime,
        Kind::Time,
        Kind::Text,
        Kind::Binary,
        Kind::Null,
    ];
    let mut rd = data;
    let mut seq = data.get(3).copied().unwrap_or(0);
    let mut columns = Vec::new();
    for i in 0..10_000 {
        let Ok(p) = read_packet(&mut rd, &mut seq, 1 << 20) else {
            break;
        };
        if i == 0 {
            let _ = parse_handshake(&p);
        }
        let _ = parse_err(&p);
        let _ = parse_prepared(&p);
        let _ = status(&p);
        if let Ok(c) = parse_column(&p) {
            columns.push(c);
            if columns.len() > 64 {
                columns.remove(0);
            }
        }
        if let Ok(values) = parse_row(&p, columns.len()) {
            for (v, c) in values.iter().zip(&columns) {
                if let Some(b) = v {
                    let _ = types::decode(types::kind(c, ReadOptions::default()), b);
                    for k in KINDS {
                        let _ = types::decode(*k, b);
                    }
                }
            }
        }
        if let Ok(values) = parse_binary_row(&p, &columns) {
            for (v, c) in values.iter().zip(&columns) {
                if let Some(b) = v {
                    let _ = types::decode_binary(types::kind(c, ReadOptions::default()), c, b);
                    for k in KINDS {
                        let _ = types::decode_binary(*k, c, b);
                    }
                }
            }
        }
    }
}

/// DRDA reply streams of a Db2 server: every data stream structure and its objects; SQLCAs,
/// descriptions (`SQLDARD`) and descriptors (`QRYDSC`) read in three representations, and query
/// data (`QRYDTA`) as rows of the columns described so far, through every value decoder (as
/// `crates/db2/tests/fuzz_smoke.rs`).
pub fn db2_replies(data: &[u8]) {
    use bicraft_db2::ddm::{self, cp};
    use bicraft_db2::types::{self, Described, Fd, Rep, Row, Slot, Wire};
    let reps: Vec<Rep> = ["QTDSQLASC", "QTDSQLX86", "QTDSQL370"]
        .iter()
        .filter_map(|t| Rep::new(t, None, None, None).ok())
        .collect();
    let mut rd = data;
    let mut described: Vec<Described> = Vec::new();
    let mut wires: Vec<Wire> = Vec::new();
    for _ in 0..10_000 {
        let Ok(d) = ddm::read_dss(&mut rd, 1 << 20) else {
            break;
        };
        let Ok(objects) = ddm::objects(&d.data) else {
            continue;
        };
        for (code, body) in objects {
            let _ = ddm::param(body, cp::SVRCOD);
            let _ = ddm::param_u16(body, cp::SECCHKCD);
            match code {
                cp::SQLCARD => {
                    for rep in &reps {
                        let _ = types::sqlca(&mut Fd::new(body, *rep));
                    }
                }
                cp::SQLDARD => {
                    for rep in &reps {
                        if let Ok((_, cols)) = types::sqldard(&mut Fd::new(body, *rep)) {
                            described = cols;
                        }
                    }
                }
                cp::QRYDSC => {
                    if let Ok(w) = types::qrydsc(body) {
                        wires = w;
                    }
                }
                cp::QRYDTA => {
                    for rep in &reps {
                        let slots: Vec<Slot> = wires
                            .iter()
                            .zip(&described)
                            .filter_map(|(w, d)| {
                                Some(Slot {
                                    kind: types::kind(*w, d, *rep).ok()?,
                                    nullable: w.nullable,
                                })
                            })
                            .collect();
                        let mut fd = Fd::new(body, *rep);
                        for _ in 0..10_000 {
                            match types::row(&mut fd, &slots, 1 << 20) {
                                Ok(Row::Values(_) | Row::Waiting(..) | Row::Skip) if fd.rest() > 0 => {}
                                _ => break,
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// SAP HANA reply streams (same logic as `crates/hana/tests/fuzz_smoke.rs`): each message read
/// with a size cap, each part through its parser: result-set metadata, rows of the columns
/// described so far (every value decoder), errors, field lists, the server's sign-in data and
/// its proof, option lists.
pub fn hana_replies(data: &[u8]) {
    use bicraft_hana::auth::{self, SCRAMPBKDF2SHA256, SCRAMSHA256};
    use bicraft_hana::proto::{self, Rd, part};
    use bicraft_hana::types::{self, Meta};
    let mut rd = data;
    let mut meta: Vec<Meta> = Vec::new();
    for _ in 0..10_000 {
        let Ok(m) = proto::read(&mut rd, 1 << 20) else {
            break;
        };
        for p in &m.parts {
            match p.kind {
                part::RESULT_SET_METADATA => {
                    if let Ok(cols) = types::metadata(&p.data, p.args) {
                        meta = cols;
                    }
                }
                part::RESULT_SET if !meta.is_empty() => {
                    let mut r = Rd::new(&p.data);
                    for _ in 0..p.args {
                        if types::row(&mut r, &meta, 1 << 16).is_err() {
                            break;
                        }
                    }
                }
                part::ERROR => {
                    let _ = proto::parse_errors(&p.data, p.args);
                }
                part::AUTHENTICATION => {
                    for method in [SCRAMSHA256, SCRAMPBKDF2SHA256] {
                        let _ = auth::reply_proof(method, &p.data);
                    }
                    if let Ok(f) = proto::parse_fields(&p.data) {
                        for x in f {
                            for method in [SCRAMSHA256, SCRAMPBKDF2SHA256] {
                                let _ = auth::server_data(method, x);
                            }
                        }
                    }
                }
                part::CONNECT_OPTIONS => {
                    let _ = proto::parse_options(&p.data, p.args);
                }
                _ => {
                    let _ = bicraft_hana::cesu::decode(&p.data);
                    if let Ok(b) = <[u8; 16]>::try_from(p.data.get(..16).unwrap_or_default()) {
                        let _ = types::decimal(&b);
                    }
                }
            }
        }
    }
}

/// Exasol server streams (same logic as `crates/exasol/tests/fuzz_smoke.rs`): the WebSocket
/// messages (1 MiB cap each, pings answered into a sink), each text message through the reply
/// parsers: the error, the public key and the RSA key built from it, an execute answer's result
/// set (every value decoded by its column's type), a fetch answer against the columns read so far.
pub fn exasol_replies(data: &[u8]) {
    use bicraft_exasol::json::Json;
    use bicraft_exasol::proto::{self, Reply};
    use bicraft_exasol::rsa::PublicKey;
    use bicraft_exasol::types::{self, DataType};
    use bicraft_exasol::ws::{self, Message};
    use std::io::{Read, Write};
    struct Stream<'a>(&'a [u8]);
    impl Read for Stream<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(buf)
        }
    }
    impl Write for Stream<'_> {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut s = Stream(data);
    let mut columns: Vec<DataType> = Vec::new();
    for _ in 0..10_000 {
        let Ok(m) = ws::read_message(&mut s, 1 << 20) else {
            break;
        };
        let Message::Text(text) = m else {
            continue;
        };
        let Ok(Reply::Ok(data)) = proto::reply(&text) else {
            let _ = bicraft_exasol::json::parse(&text);
            continue;
        };
        if let Ok((n, e)) = proto::public_key(&data) {
            let _ = PublicKey::from_hex(&n, &e).map(|k| k.encrypt_password("pw"));
        }
        if let Ok(rs) = proto::result_set(&data) {
            columns = rs.columns.iter().map(|c| c.ty.clone()).collect();
            for (ty, col) in columns.iter().zip(&rs.data) {
                for v in col {
                    let _ = types::value(ty, v, 1 << 16);
                }
            }
        } else if !columns.is_empty()
            && let Ok((_, cols)) = proto::fetched(&data, columns.len())
        {
            for (ty, col) in columns.iter().zip(&cols) {
                for v in col {
                    let _ = types::value(ty, v, 1 << 16);
                }
            }
        }
        if let Json::Obj(members) = &data {
            for (_, v) in members {
                let _ = DataType::parse(v);
            }
        }
    }
}

/// The OData readers over one input: `$metadata` (CSDL), the URL checks, the value readers, an
/// entity-set page against a column of every type and against complex, collection, duration and
/// navigation properties ([`ODATA_SHAPES`]); a WebHDFS listing and folder URL; a Google
/// Drive error answer and spreadsheet URL; the Google Analytics account list,
/// metadata, report page and error answer; Smartsheet's list pages, sheet and report pages and
/// error answers; SDMX-CSV data messages in each display format.
pub fn odata_payloads(data: &[u8]) {
    use bicraft_data::html;
    use bicraft_webdata::{
        csdl, google_analytics, google_sheets, hdfs, http, legacy, odata, odata_nav, sdmx, smartsheet,
    };
    let columns: Vec<csdl::Property> = [
        ("s", "Edm.String"),
        ("b", "Edm.Boolean"),
        ("i8", "Edm.SByte"),
        ("i16", "Edm.Int16"),
        ("i32", "Edm.Int32"),
        ("i64", "Edm.Int64"),
        ("f", "Edm.Single"),
        ("d", "Edm.Double"),
        ("m", "Edm.Decimal"),
        ("dt", "Edm.Date"),
        ("t", "Edm.DateTime"),
        ("o", "Edm.DateTimeOffset"),
        ("tod", "Edm.TimeOfDay"),
        ("bin", "Edm.Binary"),
    ]
    .into_iter()
    .filter_map(|(n, e)| csdl::Property::primitive(n, e))
    .collect();
    let _ = legacy::from_atom(data, "http://h/s/X");
    let _ = hdfs::statuses(data);
    let _ = google_sheets::answer_error("x", 403, data);
    let _ = google_analytics::answer_error("x", 429, data);
    let _ = google_analytics::parse_accounts(data);
    let _ = google_analytics::parse_metadata(data);
    let _ = google_analytics::parse_report(data, &["date", "country"], &["activeUsers", "purchaseRevenue"]);
    let _ = smartsheet::parse_page_list(data, smartsheet::ItemKind::Sheet);
    let _ = smartsheet::parse_key_list(data, None);
    let _ = smartsheet::parse_table(data, false);
    let _ = smartsheet::parse_table(data, true);
    let _ = smartsheet::answer_error("x", 429, data);
    for d in [
        sdmx::Display::CodesAndLabels,
        sdmx::Display::Codes,
        sdmx::Display::Labels,
    ] {
        let _ = sdmx::parse(data, d, 10_000);
    }
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = smartsheet::parse_iso(text);
        let _ = sdmx::display(text);
        let _ = hdfs::options(
            "Hdfs.Files",
            &[bicraft_data::connect::Arg::Text(text.to_string())],
        );
        let _ = google_sheets::spreadsheet_id(text);
        let _ = csdl::parse(text);
        let limits = html::Limits {
            max_nodes: 100_000,
            max_cells: 1_000_000,
            ..html::Limits::default()
        };
        if let Ok(doc) = html::parse(text, &limits) {
            let mut budget = 2_000_000u64;
            for t in doc.table_nodes() {
                let _ = doc.table(t, &limits, &mut budget);
            }
            if let Ok(s) = html::Selector::parse(text.get(..text.len().min(200)).unwrap_or("td")) {
                let _ = doc.select(0, &s, &mut budget);
            }
        }
        if http::check_url(text).is_ok() {
            let _ = http::join_path(text, text);
            let _ = http::with_query(text, &[(text.to_string(), text.to_string())]);
        }
        for s in text.split('"').take(1000) {
            let _ = odata::date(s);
            let _ = odata::time(s);
            let _ = bicraft_env::encode::unbase64(s);
            let _ = odata::duration(s);
        }
    }
    let _ = odata::page_rows(data, &columns);
    if let Ok(m) = csdl::parse(ODATA_SHAPES) {
        let _ = odata_nav::page_entities(data, m.clone(), "Customers");
        let _ = odata_nav::function_answers(data, m);
    }
}

/// A `$metadata` with complex, collection, duration and navigation properties, a singleton and
/// function imports of each return shape (the shapes of the test server's `/sales/` service),
/// which [`odata_payloads`] reads its pages and function answers against.
const ODATA_SHAPES: &str = r#"<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx"><edmx:DataServices>
<Schema Namespace="Sales" xmlns="http://docs.oasis-open.org/odata/ns/edm">
<ComplexType Name="Point"><Property Name="Lat" Type="Edm.Double"/><Property Name="Lon" Type="Edm.Double"/></ComplexType>
<ComplexType Name="Address"><Property Name="City" Type="Edm.String"/><Property Name="Zip" Type="Edm.String"/><Property Name="Geo" Type="Sales.Point"/><Property Name="Next" Type="Sales.Address"/></ComplexType>
<EntityType Name="Customer"><Key><PropertyRef Name="ID"/></Key><Property Name="ID" Type="Edm.Int32"/><Property Name="Name" Type="Edm.String"/>
<Property Name="Address" Type="Sales.Address"/><Property Name="Tags" Type="Collection(Edm.String)"/><Property Name="Visits" Type="Collection(Sales.Address)"/>
<Property Name="Wait" Type="Edm.Duration"/><NavigationProperty Name="Orders" Type="Collection(Sales.Order)"/><NavigationProperty Name="Manager" Type="Sales.Customer"/></EntityType>
<EntityType Name="Order"><Key><PropertyRef Name="ID"/></Key><Property Name="ID" Type="Edm.Int32"/><Property Name="Amount" Type="Edm.Decimal"/>
<NavigationProperty Name="Customer" Type="Sales.Customer"/></EntityType>
<Function Name="Top"><Parameter Name="Count" Type="Edm.Int32" Nullable="false"/><ReturnType Type="Collection(Sales.Customer)"/></Function>
<Function Name="ByName"><Parameter Name="Name" Type="Edm.String"/><ReturnType Type="Sales.Customer"/></Function>
<Function Name="Total"><Parameter Name="Customer" Type="Edm.Int64"/><Parameter Name="Min" Type="Edm.Decimal"/><ReturnType Type="Edm.Decimal"/></Function>
<Function Name="AddressOf"><Parameter Name="On" Type="Edm.Date"/><ReturnType Type="Sales.Address"/></Function>
<Function Name="Tags"><ReturnType Type="Collection(Edm.String)"/></Function>
<Function Name="Wait"><ReturnType Type="Edm.Duration"/></Function>
<EntityContainer Name="C"><EntitySet Name="Customers" EntityType="Sales.Customer"/><EntitySet Name="Orders" EntityType="Sales.Order"/>
<Singleton Name="Me" Type="Sales.Customer"/><FunctionImport Name="Top" Function="Sales.Top" EntitySet="Customers"/><FunctionImport Name="ByName" Function="Sales.ByName" EntitySet="Customers"/>
<FunctionImport Name="Total" Function="Sales.Total"/><FunctionImport Name="AddressOf" Function="Sales.AddressOf"/><FunctionImport Name="Tags" Function="Sales.Tags"/><FunctionImport Name="Wait" Function="Sales.Wait"/></EntityContainer>
</Schema></edmx:DataServices></edmx:Edmx>"#;

// ------------------------------------------------------------------------------------------------
// Power Query (M) and the connectors' answers

/// M text parsed and evaluated together, as a query and as the one cell of a table (which forces
/// a value the query would leave unread), with no file access and no connector. The default
/// `bicraft_data::Limits`, except a 5 s wall-clock cap (half libFuzzer's `-timeout=10`): an
/// input that outlives it is a finding, the cap having failed to stop it.
pub fn m_evaluate(data: &[u8]) {
    use bicraft_data::{Error, Limits, m::load_m};
    let text = String::from_utf8_lossy(data);
    // An endless list runs to this limit, twice: well under libFuzzer's 10 s.
    let limits = Limits {
        max_millis: 1_000,
        ..Limits::default()
    };
    for expr in [text.to_string(), format!("#table({{\"A\"}}, {{{{{text}}}}})")] {
        // `load_m` turns a panic on its evaluation thread into this error.
        if let Err(Error::LimitExceeded(m)) = load_m(&expr, &limits)
            && m == "M evaluation aborted"
        {
            panic!("the M evaluator panicked");
        }
    }
}

/// A statement for the local SQL engine (SQLite and DuckDB views, `Odbc.Query`): parsed in both
/// dialects and run over the engine's built-in tables.
pub fn local_sql(data: &[u8]) {
    bicraft_data::m::local_sql::fuzz::exercise(&String::from_utf8_lossy(data));
}

/// An Excel 97-2003 workbook (`.xls`): a compound file, or the bare records.
pub fn xls_read(data: &[u8]) {
    bicraft_data::m::workbooks::fuzz::xls(data);
}

/// A ZIP archive as Get data lists it: its directory, then its files unpacked, 1 MiB in all.
pub fn zip_read(data: &[u8]) {
    bicraft_data::m::navigate::archive::exercise(data, 1 << 20);
}

/// The parts of an Excel binary workbook (`.xlsb`) or an OpenDocument sheet (`.ods`), documents.
pub fn workbook_parts(data: &[u8]) {
    let docs = docs(data);
    let parts: Vec<(&str, &[u8])> = docs.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
    bicraft_data::m::workbooks::fuzz::parts(&parts);
}

/// A Snowflake SQL API answer: three frames, the statement's HTTP 200 answer and partitions 1
/// and 2 (plain or gzip JSON), read with a 1 MiB body cap and at most 10 000 rows.
pub fn snowflake_answers(data: &[u8]) {
    let _ = bicraft_snowflake::read_answer(&frames(data, 3), 1 << 20, 10_000);
}

/// A Databricks Statement Execution API answer: four frames, read in the order a query asks for
/// them (the statement's answer, then each chunk and external link's file), at most 10 000 rows.
pub fn databricks_answers(data: &[u8]) {
    let _ = bicraft_databricks::read_answer(&frames(data, 4), 10_000);
}

/// A BigQuery REST answer: three frames, the `jobs.query` response then the
/// `jobs.getQueryResults` responses that follow it (polls, then pages), at most 10 000 rows.
pub fn bigquery_answers(data: &[u8]) {
    let _ = bicraft_bigquery::read_answer(&frames(data, 3), 10_000);
}

/// Salesforce REST answers: three frames, an object's `describe` then two `query` pages read in
/// order (`nextRecordsUrl` checks, every field against its type), at most 10 000 rows; then the
/// first frame as a report run (tabular detail rows, columns by label).
pub fn salesforce_answers(data: &[u8]) {
    let frames = frames(data, 3);
    let _ = bicraft_salesforce::read_answer(&frames, 10_000);
    let _ = bicraft_salesforce::read_report(frames.first().copied().unwrap_or_default(), 10_000);
}

/// A ClickHouse HTTP answer in `JSONCompactEachRowWithNamesAndTypes` (names, types, then one JSON
/// array per row, an exception text possibly in place of a row), at most 10 000 rows.
pub fn clickhouse_answers(data: &[u8]) {
    let _ = bicraft_clickhouse::read_answer(data, 10_000);
}

/// Trino's client-protocol pages (JSON documents one after the other: `nextUri`, `columns`,
/// `data`, an `error`), read until one has no `nextUri`, at most 10 000 rows.
pub fn trino_pages(data: &[u8]) {
    let _ = bicraft_trino::read_answer(data, 10_000);
}

/// An Azure Data Explorer answer, read both as a v2 query answer (a JSON array of frames: the
/// data set header, tables or progressive fragments, the completion with its errors) and as a v1
/// management answer (`Tables`), at most 10 000 rows.
pub fn kusto_answers(data: &[u8]) {
    let _ = bicraft_kusto::read_answer(data, 10_000);
    let _ = bicraft_kusto::read_v1(data, 10_000);
}

/// An Analysis Services answer (XML for Analysis over SOAP: a rowset with its inline schema, a SOAP
/// fault, an exception inside the result; the multidimensional data set of an MDX query), at most
/// 10 000 rows.
pub fn xmla_answers(data: &[u8]) {
    let _ = bicraft_xmla::read_answer(data, 10_000);
    let _ = bicraft_xmla::read_mddataset(data, 10_000);
}

/// An Azure Storage answer, read as each answer the connector reads: a Blob listing of
/// containers and of blobs (XML, `NextMarker`), a Data Lake path listing (JSON), a Table service
/// listing of tables and of entities (JSON) and an error body (XML or JSON), at most 10 000
/// items.
pub fn azstorage_answers(data: &[u8]) {
    let _ = bicraft_azstorage::read_containers(data, 10_000);
    let _ = bicraft_azstorage::read_blobs(data, 10_000);
    let _ = bicraft_azstorage::read_paths(data, 10_000);
    let _ = bicraft_azstorage::read_tables(data, 10_000);
    let _ = bicraft_azstorage::read_entities(data, 10_000);
    let _ = bicraft_azstorage::read_error(data);
}

/// An Amazon S3 answer, read as each answer the connector reads: a ListBuckets page, a
/// ListObjectsV2 page (objects and common prefixes) and an error body, at most 10 000 items.
pub fn amazons3_answers(data: &[u8]) {
    let _ = bicraft_amazons3::read_buckets(data, 10_000);
    let _ = bicraft_amazons3::read_objects(data, 10_000);
    let _ = bicraft_amazons3::read_error(data);
}

/// An Amazon Athena answer, read as each answer the connector reads: a page of catalogs,
/// databases or tables, a query's status, a page of results (each cell read as every column type
/// the connector maps) and an error body, at most 1 000 items.
pub fn athena_answers(data: &[u8]) {
    use bicraft_data::connect::RemoteType;
    let _ = bicraft_athena::read_catalogs(data, 1000);
    let _ = bicraft_athena::read_databases(data, 1000);
    let _ = bicraft_athena::read_tables(data, 1000);
    let _ = bicraft_athena::read_status(data);
    let _ = bicraft_athena::answer::read_started(data);
    let _ = bicraft_athena::read_error(data);
    if let Ok(r) = bicraft_athena::read_results(data, 1000) {
        for (name, ty) in &r.columns {
            let _ = bicraft_athena::types::column(name, ty);
        }
        for cell in r.rows.iter().flatten().take(1000) {
            for ty in [
                RemoteType::Logical,
                RemoteType::Int64,
                RemoteType::Double,
                RemoteType::Decimal,
                RemoteType::Date,
                RemoteType::DateTime,
                RemoteType::Text,
            ] {
                let _ = bicraft_athena::types::value(cell.as_deref(), ty);
            }
        }
    }
}

/// A Delta Sharing answer, read as each answer the connector reads: the newline-delimited JSON of a
/// table query (protocol, metadata with its Delta schema, files), a listing page, an error body,
/// a profile file and a Delta schema, at most 10 000 items and files, lines of at most 1 MiB.
pub fn deltasharing_answers(data: &[u8]) {
    let caps = bicraft_deltasharing::AnswerCaps {
        max_line: 1 << 20,
        max_files: 10_000,
    };
    let _ = bicraft_deltasharing::read_answer(data, &caps);
    let _ = bicraft_deltasharing::read_list(data, 10_000);
    let _ = bicraft_deltasharing::read_error(data);
    let _ = bicraft_deltasharing::read_profile(data);
    let _ = bicraft_deltasharing::read_schema(&String::from_utf8_lossy(data));
}

/// An Azure Cosmos DB answer, read as each answer the connector reads: a page of databases or
/// collections (their ids), a page of documents (each converted to an M value) and an error
/// body, at most 10 000 items.
pub fn cosmosdb_answers(data: &[u8]) {
    let _ = bicraft_cosmosdb::read_ids(data, "Databases", 10_000);
    let _ = bicraft_cosmosdb::read_ids(data, "DocumentCollections", 10_000);
    if let Ok(p) = bicraft_cosmosdb::read_page(data, "Documents", 10_000) {
        for d in p.items {
            let _ = bicraft_cosmosdb::answer::value(d);
        }
    }
    let _ = bicraft_cosmosdb::read_error(data);
}

/// An Azure Resource Graph answer, read as the connector reads it: one page (the table or
/// object-array format), every cell converted to its column's M type, and an error body, at most
/// 10 000 rows; and an Azure Cost Management answer (a list or one object), each item read as
/// every table's row.
pub fn resourcegraph_answers(data: &[u8]) {
    if let Ok(p) = bicraft_resourcegraph::read_page(data, 10_000) {
        let types: Vec<_> = p
            .columns
            .iter()
            .map(|c| bicraft_resourcegraph::answer::remote_type(&c.ty))
            .collect();
        for row in p.rows {
            for (v, ty) in row.into_iter().zip(&types) {
                let _ = bicraft_resourcegraph::answer::cell(v, *ty);
            }
        }
    }
    // Azure Cost Management's lists and single objects, each item as every table reads it
    for single in [false, true] {
        if let Ok(p) = bicraft_resourcegraph::cost::read_page(data, single, 10_000) {
            for item in p.items {
                for t in bicraft_resourcegraph::cost::TABLES {
                    let _ = bicraft_resourcegraph::cost::row(item.clone(), t);
                }
            }
        }
    }
    let _ = bicraft_resourcegraph::read_error(data);
}

/// LDAP messages: an answer the Active Directory client reads (its entries converted to rows) and
/// a request the test server reads, under small size caps.
pub fn ldap_messages(data: &[u8]) {
    use bicraft_ldap::message::{self, Limits, Response};
    let limits = Limits {
        max_message: 1 << 20,
        max_attributes: 1000,
        max_values: 10_000,
    };
    let _ = bicraft_ldap::ber::element_len(data, limits.max_message);
    if let Ok((_, Response::Entry(e))) = message::read_response(data, &limits) {
        let _ = bicraft_ldap::entry_row(e);
    }
    let _ = message::read_request(data, &limits);
}

// ------------------------------------------------------------------------------------------------
// bicraft-cli serve

/// A request head through the HTTP endpoint's parsing, routing and authentication
/// (`bicraft_mcp::http::fuzz_request`): a head that parses has a rooted path, at most the
/// server's header count, and no control byte (a tab aside) in any header value.
pub fn http_request(data: &[u8]) {
    if let Some(head) = bicraft_mcp::http::fuzz_request(data) {
        assert!(head.path.starts_with('/'), "{head:?}");
        assert!(head.headers.len() <= 64, "{head:?}");
        for (name, value) in &head.headers {
            assert!(
                !value.bytes().any(|b| b < b' ' && b != b'\t'),
                "a control byte passed in {name}: {value:?}"
            );
        }
    }
}

/// The caps of a fuzzed extraction: small, but an entry can pass 1 MiB (the expansion check).
const ZIP_LIMITS: bicraft_opc::ZipLimits = bicraft_opc::ZipLimits {
    max_entries: 1000,
    max_entry_bytes: 4 << 20,
    max_total_bytes: 8 << 20,
    max_ratio: 1000,
};

/// The workspace sandbox the extracted names resolve in: an empty folder, the
/// same for every run (libFuzzer ends the process without running destructors).
fn zip_root() -> Option<&'static bicraft_engine::ServerConfig> {
    static ROOT: OnceLock<Option<bicraft_engine::ServerConfig>> = OnceLock::new();
    ROOT.get_or_init(|| {
        let dir = std::env::temp_dir().join("bicraft-fuzz-zip");
        std::fs::create_dir_all(&dir).ok()?;
        bicraft_engine::ServerConfig::new(&dir).ok()
    })
    .as_ref()
}

/// An uploaded archive as `bicraft-cli serve` extracts it (`POST /w/<id>/files/` with
/// `application/zip`): `for_each_zip_entry` under small caps, every entry read to its end, every
/// name plain, relative and resolved by the workspace sandbox inside its folder.
pub fn zip_extract(data: &[u8]) {
    let root = zip_root();
    let _ = bicraft_opc::for_each_zip_entry(std::io::Cursor::new(data), &ZIP_LIMITS, |entry, r| {
        let name = entry.name.as_str();
        assert!(
            !name.is_empty() && !name.starts_with(['/', '\\']) && !name.contains('\0'),
            "{name:?}"
        );
        assert!(
            name.split(['/', '\\'])
                .all(|p| !p.is_empty() && p != "." && p != ".." && !p.contains(':')),
            "{name:?}"
        );
        if let Some(root) = root
            && let Ok(p) = root.resolve(name)
        {
            assert!(p.starts_with(root.root()), "{name:?} resolved to {}", p.display());
        }
        std::io::copy(r, &mut std::io::sink()).map_err(|e| e.to_string())?;
        Ok(())
    });
}

/// The nonce of the request and the time (2026-12-13) an `ocsp_answer` input is checked against:
/// the same as in `crates/http/tests/fuzz_smoke.rs`.
const OCSP_NONCE: &[u8] = b"bicraft fuzz ocsp";
const OCSP_NOW: i64 = 1_797_120_000;

/// An OCSP answer about a client certificate, checked as the server checks a responder's answer
/// (`bicraft_http::check_answer`): three frames, the DER answer, the client certificate and its
/// issuer's certificate.
pub fn ocsp_answer(data: &[u8]) {
    let f = frames(data, 3);
    let _ = bicraft_http::check_answer(f[0], f[1], f[2], OCSP_NONCE, OCSP_NOW);
}

// ------------------------------------------------------------------------------------------------
// Readers added by G287: files, texts and answers read outside the formats above

/// libFuzzer's panic hook ends the process at the panic itself. The readers that run third-party
/// code under `catch_unwind` answer with an error instead: for them only a panic that comes out
/// is a finding (the `fuzz_target!` macro still ends on that one).
fn caught_panics_are_answers() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::panic::set_hook(Box::new(|_| {})));
}

pub fn report_image(data: &[u8]) {
    caught_panics_are_answers();
    let _ = bicraft_render::image_size(data);
    let _ = bicraft_render::image_rgba(data, 32);
}

pub fn font_faces(data: &[u8]) {
    caught_panics_are_answers();
    use bicraft_render::face_server;
    let _ = face_server::parse(&String::from_utf8_lossy(data));
    if let Some(answer) = face_server::decode(data) {
        let _ = face_server::encode(&answer);
    }
    // the index of a folder's fonts is kept for the process: each input has a folder of its own
    let dir = scratch(true);
    let _ = std::fs::write(dir.join("fuzz.ttf"), data);
    let server = face_server::FaceServer::new(vec![dir.clone()], false);
    let _ = server.answer("fr/61-e9-5d0");
    let _ = std::fs::remove_dir_all(dir);
}

/// A folder of this process under the system's temporary folder; `fresh`: a new one.
fn scratch(fresh: bool) -> std::path::PathBuf {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = if fresh {
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    } else {
        0
    };
    let dir = std::env::temp_dir().join(format!("bicraft-fuzz-{}-{n}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn arrow_read(data: &[u8]) {
    let caps = bicraft_data::arrow::Caps {
        max_rows: 10_000,
        max_columns: 64,
        max_bytes: 1 << 20,
    };
    if let Ok(b) = bicraft_data::arrow::read(data, &caps) {
        assert!(b.columns.iter().all(|c| c.len() <= caps.max_rows));
        let _ = bicraft_data::arrow::write_stream(&b);
    }
}

pub fn data_snapshot(data: &[u8]) {
    let limits = bicraft_data::Limits {
        max_bytes: 4 << 20,
        max_rows: 100_000,
        ..bicraft_data::Limits::default()
    };
    let _ = bicraft_data::store::read_snapshot(data, &limits);
    let _ = bicraft_data::store::read_head(data);
    let packed = miniz_oxide::deflate::compress_to_vec(data, 1);
    for version in [1u8, 2] {
        let mut file = b"BICRAFT-DATA\0\0\0\0".to_vec();
        file.extend_from_slice(&[version, 0, 0, 0]);
        file.extend_from_slice(&(packed.len() as u64).to_le_bytes());
        file.extend_from_slice(&packed);
        let _ = bicraft_data::store::read_snapshot(&file, &limits);
        let _ = bicraft_data::store::read_head(&file[..]);
    }
    // the rows of one piece, in a file whose directory says how long it is
    let text = |t: &str| [&(t.len() as u32).to_le_bytes()[..], t.as_bytes()].concat();
    let directory = [
        &text("t")[..],
        &text("p"),
        &0u32.to_le_bytes(),
        &65_536u32.to_le_bytes(),
        &1u32.to_le_bytes(),
        &text("T"),
        &7u64.to_le_bytes(),
        &text("m"),
        &3u64.to_le_bytes(),
        &1u32.to_le_bytes(),
        &text("c"),
        &[8],
        &(packed.len() as u64).to_le_bytes(),
        &(data.len() as u64).to_le_bytes(),
    ];
    let directory = miniz_oxide::deflate::compress_to_vec(&directory.concat(), 1);
    let length = (directory.len() as u64).to_le_bytes();
    let magic = &b"BICRAFT-DATA\0\0\0\0\x02\0\0\0"[..];
    let file = [magic, &length, &directory, &packed].concat();
    let _ = bicraft_data::store::read_snapshot(&file, &limits);
}

const FILE_QUERIES: &[(&str, &str)] = &[
    (
        "f.csv",
        "let S = Csv.Document(File.Contents(\"@\"), [Delimiter=\",\", Encoding=65001, QuoteStyle=QuoteStyle.Csv]), H = Table.PromoteHeaders(S, [PromoteAllScalars=true]), T = Table.TransformColumnTypes(H, {{\"a\", Int64.Type}, {\"b\", type number}, {\"c\", type date}}) in T",
    ),
    (
        "f.csv",
        "Csv.Document(File.Contents(\"@\"), [Delimiter=\"||\", Columns=3, Encoding=1200, QuoteStyle=QuoteStyle.None])",
    ),
    (
        "f.json",
        "let S = Json.Document(File.Contents(\"@\")), T = Table.FromList(S, Splitter.SplitByNothing(), null, null, ExtraValues.Error), E = Table.ExpandRecordColumn(T, \"Column1\", {\"a\", \"b\"}, {\"a\", \"b\"}), C = Table.TransformColumnTypes(E, {{\"a\", Int64.Type}, {\"b\", type text}}) in C",
    ),
    (
        "f.xlsx",
        "let S = Excel.Workbook(File.Contents(\"@\"), null, true), D = S{[Item=\"S\",Kind=\"Sheet\"]}[Data], H = Table.PromoteHeaders(D, [PromoteAllScalars=true]), T = Table.TransformColumnTypes(H, {{\"a\", Int64.Type}, {\"b\", type text}}) in T",
    ),
    ("f.xlsx", "Excel.Workbook(File.Contents(\"@\"), true)"),
    (
        "f.parquet",
        "let S = Parquet.Document(File.Contents(\"@\")), T = Table.TransformColumnTypes(S, {{\"n\", Int64.Type}, {\"t\", type text}}) in T",
    ),
    ("f.xml", "Xml.Tables(File.Contents(\"@\"))"),
    (
        "f.txt",
        "Table.FromColumns({Lines.FromBinary(File.Contents(\"@\"), null, null, 1252)})",
    ),
];

pub fn local_files(data: &[u8]) {
    let dir = &scratch(false);
    let f = frames(data, 2);
    let pick = usize::from(f[0].first().copied().unwrap_or(0)) % FILE_QUERIES.len();
    let (name, query) = FILE_QUERIES[pick];
    let path = dir.join(name);
    if name == "f.xlsx" {
        let mut pkg = bicraft_opc::Package::default();
        for (n, d) in docs(f[1]) {
            pkg.put(&n, d, false);
        }
        let Ok(bytes) = pkg.to_bytes() else { return };
        std::fs::write(&path, bytes).unwrap();
    } else {
        std::fs::write(&path, f[1]).unwrap();
    }
    let opts = bicraft_data::SourceOptions {
        limits: bicraft_data::Limits {
            max_rows: 100_000,
            max_steps: 2_000_000,
            max_millis: 1_000,
            ..bicraft_data::Limits::default()
        },
        file_roots: vec![dir.clone()],
        ..bicraft_data::SourceOptions::default()
    };
    let query = query.replace('@', &path.to_string_lossy());
    if let Err(bicraft_data::Error::LimitExceeded(m)) = bicraft_data::m::load_m_with(&query, &opts)
        && m == "M evaluation aborted"
    {
        panic!("the M evaluator panicked on {query}");
    }
}

pub fn pdf_read(data: &[u8]) {
    let caps = bicraft_data::pdf::Caps {
        max_ops: 200_000,
        max_stream_bytes: 1 << 20,
        max_total_bytes: 4 << 20,
        max_glyphs: 100_000,
        max_cmap_entries: 100_000,
        ..bicraft_data::pdf::Caps::default()
    };
    for enforce_border_lines in [false, true] {
        let options = bicraft_data::pdf::Options {
            enforce_border_lines,
            ..bicraft_data::pdf::Options::default()
        };
        if let Ok(pages) = bicraft_data::pdf::pages(data, &caps, &options) {
            let _ = bicraft_data::pdf::tables(&pages, true);
        }
    }
}

pub fn odbc_connection_string(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    if let Ok(pairs) = bicraft_data::m::odbc_drivers::parse(&text) {
        assert!(pairs.len() <= bicraft_data::m::odbc_drivers::MAX_ATTRIBUTES);
        let _ = bicraft_data::m::odbc_drivers::reach(&pairs);
    }
    let _ = bicraft_data::m::odbc_drivers::target_of(&text);
}

pub fn oledb_connection_string(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    if let Ok(pairs) = bicraft_data::m::oledb_providers::parse(&text) {
        assert!(pairs.len() <= bicraft_data::m::oledb_providers::MAX_PROPERTIES);
        let _ = bicraft_data::m::oledb_providers::reach(&pairs);
    }
    let _ = bicraft_data::m::oledb_providers::source_of(&text);
}

pub fn bpa_rules(data: &[u8]) {
    let f = frames(data, 3);
    let text = String::from_utf8_lossy(f[0]);
    let scope = String::from_utf8_lossy(f[1]);
    let rules = bicraft_bpa::parse_rules(&text, "fuzz").or_else(|_| {
        let rule = serde_json::json!([{"ID": "R", "Scope": scope, "Expression": text}]);
        bicraft_bpa::parse_rules(&rule.to_string(), "fuzz")
    });
    let Ok(rules) = rules else { return };
    let mut model = dax_model().clone();
    if let Some(m) = model.tables.iter_mut().find_map(|t| t.measures.first_mut()) {
        m.expression = String::from_utf8_lossy(f[2]).into_owned();
    }
    let few = rules.rules.len().min(8);
    let _ = bicraft_bpa::analyze(&model, &rules.rules[..few], &bicraft_bpa::Options::default());
}

pub fn script_exchange(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let _ = bicraft_scripts::exchange::read_records(&text, 10_000);
    if let Ok(t) = bicraft_scripts::exchange::read_table(&text, 10_000) {
        let _ = bicraft_scripts::exchange::write_table(&t);
    }
}

pub fn format_strings(data: &[u8]) {
    use bicraft_locale::{Locale, datefmt, lcid, parse, vb};
    let Some((head, rest)) = data.split_first_chunk::<8>() else {
        return;
    };
    let x = f64::from_le_bytes(*head);
    let Some((c, rest)) = rest.split_first() else {
        return;
    };
    let all = Locale::all();
    let Some(loc) = all.get(usize::from(*c) % all.len()) else {
        return;
    };
    let text = String::from_utf8_lossy(rest);
    let _ = parse::value(&text, loc);
    let _ = lcid(&text);
    let _ = Locale::find(&text);
    let _ = vb::is_date_format(&text);
    for v in [
        vb::Value::Number(x),
        vb::Value::Text(&text),
        vb::Value::Bool(true),
    ] {
        for s in [vb::format(v, &text, loc), vb::format_ungrouped(v, &text, loc)]
            .into_iter()
            .flatten()
        {
            assert!(s.len() < 1 << 20, "{} bytes from one format", s.len());
        }
    }
    let _ = vb::format_date(x, &text, loc);
    let _ = vb::format_number(x, &text, loc);
    if let Some(p) = datefmt::DateParts::from_serial(x) {
        let _ = datefmt::format(&p, &text, loc);
    }
}

pub fn visual_sources(data: &[u8]) {
    caught_panics_are_answers();
    let files: std::collections::BTreeMap<String, String> = docs(data)
        .into_iter()
        .map(|(n, d)| (n, String::from_utf8_lossy(&d).into_owned()))
        .collect();
    if let Some(entry) = files.keys().next().cloned() {
        let _ = bicraft_tsbuild::bundle(&files, &entry);
        let options = bicraft_tsbuild::Options {
            externals: files.clone().into_iter().collect(),
            minify: true,
            source_map: true,
            ..Default::default()
        };
        let _ = bicraft_tsbuild::bundle_with(&files, &entry, &options);
        let one = std::collections::BTreeMap::from([("a.js".to_string(), String::new())]);
        let _ = bicraft_tsbuild::bundle_with(&one, "a.js", &options);
        for text in files.values() {
            let small = bicraft_tsbuild::minify_css(text);
            assert_eq!(bicraft_tsbuild::minify_css(&small), small);
        }
    }
}

const SECRET: &[u8] = b"an embed secret of the fuzz tests, not a real one";
const NOW: u64 = 1_800_000_000;

pub fn auth_tokens(data: &[u8]) {
    use bicraft_auth::{acl, b64, embed, jwk, jwt, proxy, scope, signin, tokens};
    let Ok(key) = &embed::EmbedKey::new(SECRET) else {
        return;
    };
    let text = String::from_utf8_lossy(data);
    let _ = embed::verify_at(key, &text, "ws", NOW);
    let _ = embed::valid_id(&text);
    if let Ok(p) = jwt::parse(&text) {
        let _ = jwt::algorithm(&p, &[jwk::Alg::RS256, jwk::Alg::ES256]);
        let _ = jwt::check_times(&p.claims, NOW as i64, 60);
    }
    let _ = b64::decode(&text);
    let _ = b64::unhex(&text);
    let _ = scope::GatewayScope::decode(&text);
    let _ = signin::decode(&text);
    let _ = signin::pairs(&text);
    let _ = acl::Subject::parse(&text);
    let _ = acl::Grant::parse_text(&text);
    let _ = proxy::Cidr::parse(&text);
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let _ = embed::verify_at(key, &embed::sign_payload(key, &v), "ws", NOW);
    let _ = embed::RevokedIds::from_json(&v, NOW).map(|r| r.to_json());
    let _ = acl::Grant::parse_json(&v);
    let _ = tokens::parse(&v);
    for k in jwk::parse_set(&v) {
        for alg in [jwk::Alg::RS256, jwk::Alg::ES256] {
            if k.fits(alg) {
                let _ = k.verify(alg, b"message", &[1; 64]);
            }
        }
    }
    if let Some(claims) = v.as_object() {
        let _ = jwt::audiences(claims);
        let _ = jwt::scopes(claims);
        let _ = jwt::claim_strings(claims, "a.b", true);
        let _ = jwt::check_times(claims, NOW as i64, 60);
    }
}

pub fn mashup_read(data: &[u8]) {
    use bicraft_pbix::mashup::{DataMashup, MashupMetadata};
    if let Ok(m) = DataMashup::read(data) {
        assert_eq!(
            m.to_bytes().ok().as_deref(),
            Some(data),
            "a mashup is written as it was read"
        );
        let _ = MashupMetadata::read(&m.metadata);
    }
}

/// A package left on disk, its parts read by ranges and as streams.
pub fn package_ranges(data: &[u8]) {
    let path = scratch(false).join("ranges.pbix");
    if std::fs::write(&path, data).is_err() {
        return;
    }
    let Ok(pkg) = Package::open_deferring_if(&path, &Default::default(), &|_| true) else {
        return;
    };
    for part in &pkg.parts {
        let _ = part.bytes();
    }
    if let Some(part) = pkg.get("DataModel") {
        let _ = bicraft_pbix::large::read_data_model_streamed(part);
        let _ = bicraft_pbix::storage::read_part(part, &|f| f.size < 1 << 20, &Default::default());
    }
    let _ = pkg.to_bytes();
}

/// A PBIX of two small tables, with every storage encoding a small import has.
fn sample_pbix() -> &'static [u8] {
    static BYTES: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    BYTES.get_or_init(|| {
        let dir = scratch(true);
        let mut s = bicraft_engine::Session::new();
        let rows: String = (0..200)
            .map(|i| format!("{},R{},{}.5,2026-01-{:02}\n", i % 7, i % 13, i * 3, i % 28 + 1))
            .collect();
        for (id, p) in [
            ("model.new", serde_json::json!({"name": "Fuzz"})),
            (
                "table.import",
                serde_json::json!({"name": "Sales", "csv": format!("Key,Region,Amount,Date\n{rows}")}),
            ),
            (
                "table.import",
                serde_json::json!({"name": "Product", "csv": "Key,Name\n0,Zero\n1,One\n2,Two\n"}),
            ),
            (
                "relationship.add",
                serde_json::json!({"from": "Sales[Key]", "to": "Product[Key]"}),
            ),
            (
                "measure.add",
                serde_json::json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
            ),
            ("report.new", serde_json::json!({})),
        ] {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let path = dir.join("fuzz.pbix");
        s.execute("file.save_as", &serde_json::json!({"path": path}))
            .unwrap();
        std::fs::read(path).unwrap()
    })
}

/// The files of the sample's backup, uncompressed.
fn sample_backup() -> &'static [u8] {
    static BYTES: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    BYTES.get_or_init(|| {
        let pkg = bicraft_opc::Package::read_bytes(sample_pbix()).unwrap();
        bicraft_xpress9::decompress_datamodel(&pkg.require("DataModel").unwrap().data, 1 << 28).unwrap()
    })
}

/// `Session::execute` turns a panic into this error, so it must never come back.
fn no_panic(id: &str, r: Result<Value, String>) {
    if let Err(e) = r
        && e.starts_with("internal error")
    {
        panic!("{id}: {e}");
    }
}

pub fn model_files(data: &[u8]) {
    let dir = scratch(false);
    let f = frames(data, 2);
    let abf = bicraft_abf::Abf::parse(sample_backup()).unwrap();
    let pick = f[0].iter().take(2).fold(0usize, |a, b| a << 8 | usize::from(*b)) % abf.files().len();
    let mut w = abf.to_writer().unwrap();
    if w.replace(&abf.files()[pick].path, f[1].to_vec()).is_err() {
        return;
    }
    let Ok(bytes) = w.finish() else { return };
    let mut pkg = bicraft_opc::Package::read_bytes(sample_pbix()).unwrap();
    pkg.put("DataModel", bytes, true);
    let path = dir.join("fuzz.pbix");
    std::fs::write(&path, pkg.to_bytes().unwrap()).unwrap();
    let mut s = bicraft_engine::Session::new();
    if s.execute("file.open", &serde_json::json!({"path": path}))
        .is_err()
    {
        return;
    }
    for (id, p) in [
        (
            "table.rows",
            serde_json::json!({"table": "Sales", "sort": {"column": "Region"}, "limit": 50}),
        ),
        (
            "dax.evaluate",
            serde_json::json!({"query": "EVALUATE SUMMARIZECOLUMNS(Product[Name], Sales[Region], \"t\", [Total])", "timeout_ms": 2000}),
        ),
        ("model.storage_stats", serde_json::json!({"segments": true})),
        ("model.validate", serde_json::json!({})),
    ] {
        no_panic(id, s.execute(id, &p));
    }
}

use bicraft_engine::Session;
#[path = "../../testsupport/kept_report.rs"]
mod kept_report;

/// A file BIcraft keeps between sessions (`bicraft_engine::fuzz::kept_files`): the first byte says which.
pub fn kept_files(data: &[u8]) {
    thread_local! {
        static REPORT: Session = kept_report::report();
    }
    REPORT.with(|report| bicraft_engine::fuzz::kept_files(data, report));
}

#[path = "../../testsupport/asked_model.rs"]
pub mod asked_model;

/// A DAX query asked of a small model (`testsupport/asked_model.rs`).
pub fn dax_answers(data: &[u8]) {
    thread_local! {
        static ASKED: std::cell::RefCell<Session> = std::cell::RefCell::new(asked_model::model());
    }
    ASKED.with(|s| asked_model::ask(&mut s.borrow_mut(), data));
}

pub fn session_texts(data: &[u8]) {
    let dir = scratch(false);
    let f = frames(data, 2);
    let text = String::from_utf8_lossy(f[1]).into_owned();
    let mut s = bicraft_engine::Session::new();
    s.execute("model.new", &serde_json::json!({"name": "Fuzz"}))
        .unwrap();
    s.execute(
        "table.import",
        &serde_json::json!({"name": "T", "csv": "A,B\n1,x\n"}),
    )
    .unwrap();
    s.execute("report.new", &serde_json::json!({})).unwrap();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let file = |ext: &str| {
        let p = dir.join(format!("fuzz.{ext}"));
        std::fs::write(&p, f[1]).unwrap();
        p
    };
    let (id, params) = match f[0].first().copied().unwrap_or(0) % 9 {
        0 => match serde_json::from_str::<Value>(&text) {
            Ok(clip) => ("visual.paste", serde_json::json!({"page": page, "clip": clip})),
            Err(_) => return,
        },
        1 => {
            let v = s
                .execute(
                    "visual.add",
                    &serde_json::json!({"page": page, "visual_type": "shapeMap", "x": 0, "y": 0, "width": 300, "height": 200}),
                )
                .unwrap();
            let name = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
            drop(v);
            (
                "shape_map.set_map",
                serde_json::json!({"page": page, "visual": name, "data": text}),
            )
        }
        2 => (
            "theme.import",
            serde_json::json!({"path": file("json"), "force": true}),
        ),
        3 => ("translations.import", serde_json::json!({"path": file("csv")})),
        4 => ("project.test", serde_json::json!({"tests": file("yaml")})),
        5 => ("tmdl.apply", serde_json::json!({"script": text, "force": true})),
        6 => (
            "dax.apply_define",
            serde_json::json!({"query": text, "force": true}),
        ),
        7 => ("file.open", serde_json::json!({"path": file("bim")})),
        _ => match serde_json::from_str::<Value>(&text) {
            Ok(spec) => ("report.apply", serde_json::json!({"spec": spec, "force": true})),
            Err(_) => return,
        },
    };
    no_panic(id, s.execute(id, &params));
    let _ = s.snapshot();
}

const FHIR_DEFINITION: &[u8] = br#"{"resourceType":"StructureDefinition","id":"Patient","type":"Patient","kind":"resource","snapshot":{"element":[{"path":"Patient","max":"*"},{"path":"Patient.active","max":"1","type":[{"code":"boolean"}]},{"path":"Patient.gender","max":"1","type":[{"code":"code"}]},{"path":"Patient.birthDate","max":"1","type":[{"code":"date"}]},{"path":"Patient.name","max":"*","type":[{"code":"HumanName"}]},{"path":"Patient.multipleBirth[x]","max":"1","type":[{"code":"boolean"},{"code":"integer"}]},{"path":"Patient.deceased[x]","max":"1","type":[{"code":"boolean"},{"code":"dateTime"}]},{"path":"Patient.weight","max":"1","type":[{"code":"decimal"}]}]}}"#;

pub fn fhir_answers(data: &[u8]) {
    if let Ok(page) = bicraft_fhir::read_bundle(data, 10_000) {
        if let Ok(elements) = bicraft_fhir::schema::read_definition(FHIR_DEFINITION, "Patient") {
            for r in page.resources.clone() {
                let _ = bicraft_fhir::schema::row(&elements, r);
            }
        }
        if let Ok(t) = bicraft_fhir::rows(page.resources) {
            for row in &t.rows {
                for v in row {
                    if let bicraft_data::connect::RemoteValue::Rows(n) = v {
                        let _ = n.0.rows(10_000);
                    }
                }
            }
        }
    }
    let _ = bicraft_fhir::read_types(data, 10_000);
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(data) {
        let _ = bicraft_fhir::fold::read_params(&v, "Patient");
    }
    if let Ok(elements) = bicraft_fhir::schema::read_definition(data, "Patient") {
        let _ = bicraft_fhir::schema::columns(&elements);
    }
    let _ = bicraft_fhir::read_outcome(data);
}

pub fn opensearch_answers(data: &[u8]) {
    for d in [
        bicraft_opensearch::Dialect::OpenSearch,
        bicraft_opensearch::Dialect::Elasticsearch,
    ] {
        if let Ok(page) = bicraft_opensearch::read_page_of(d, data, 10_000) {
            let schema = page.schema.unwrap_or_default();
            for row in &page.rows {
                for ((_, ty), v) in schema.iter().zip(row) {
                    let rt = bicraft_opensearch::answer::remote_type(ty)
                        .unwrap_or(bicraft_data::connect::RemoteType::Any);
                    let _ = bicraft_opensearch::answer::value(rt, ty, v);
                }
            }
        }
    }
    let _ = bicraft_opensearch::read_error(data);
    let _ = bicraft_opensearch::search::read_pit(data);
    if let Ok(hits) = bicraft_opensearch::search::read_hits(data, 10_000) {
        for hit in &hits.hits {
            for (name, values) in &hit.fields {
                let ty = bicraft_opensearch::answer::remote_type(name)
                    .unwrap_or(bicraft_data::connect::RemoteType::Text);
                let _ = bicraft_opensearch::search::cell(ty, name, Some(values));
            }
        }
    }
}

const ORACLE_VERSIONS: [u8; 3] = [
    bicraft_oracle::proto::ccap::FIELD_VERSION_12_2,
    bicraft_oracle::proto::ccap::FIELD_VERSION_19_1_EXT_1,
    bicraft_oracle::proto::ccap::FIELD_VERSION_23_4,
];

pub fn oracle_answers(data: &[u8]) {
    use bicraft_oracle::proto::{self, Rd};
    use bicraft_oracle::{read_answer, types};
    for fv in ORACLE_VERSIONS {
        for ncharset in [proto::CHARSET_AL16UTF16, proto::CHARSET_AL32UTF8] {
            let mut r = Rd::new(data);
            for _ in 0..64 {
                if r.is_empty()
                    || read_answer(&mut r, fv, ncharset, 1 << 16, 1000, &mut |_, _| Ok(())).is_err()
                {
                    break;
                }
            }
        }
    }
    let _ = proto::accept(data);
    let _ = proto::refuse_code(data);
    let _ = proto::redirect_target(data);
    if let Ok(h) = <[u8; 8]>::try_from(data.get(..8).unwrap_or_default()) {
        let _ = proto::packet_len(&h, true, 1 << 20);
        let _ = proto::packet_len(&h, false, 1 << 20);
    }
    let _ = types::number(data);
    let _ = types::datetime(data);
    let _ = types::binary_double(data);
    let _ = types::binary_float(data);
}

/// A HiveServer2 reply, its rows read against its own schema.
pub fn hive_replies(data: &[u8]) {
    use bicraft_hive::{cli, thrift, types};
    let mut rest = data;
    let mut columns = Vec::new();
    for _ in 0..4 {
        let Ok(m) = thrift::read_message(&mut rest, 1 << 20) else {
            return;
        };
        let Some(reply) = m.body.strct(0) else { return };
        let _ = cli::status_of(reply);
        if let Ok(desc) = cli::schema_of(reply) {
            columns = desc.iter().map(types::column).collect();
        }
        if let Some(rs) = reply.strct(3) {
            let _ = types::rows(&columns, rs);
        }
    }
}

pub fn rdl_outline(data: &[u8]) {
    bicraft_rdl::fuzz(data);
}

/// One language server session over the bytes.
pub fn lsp_session(data: &[u8]) {
    let (mut output, mut log) = (Vec::new(), Vec::new());
    let _ = bicraft_lsp::serve(
        std::io::Cursor::new(data),
        &mut output,
        bicraft_lsp::Options::default(),
        &mut log,
    );
}

// ------------------------------------------------------------------------------------------------
// What the app and the workspace controller are sent

const EMBED_ORIGIN: &str = "https://portal.example.com";
/// `{"ws":"sales","file":"a.pbix"}` as an embed token.
const EMBED_TOKEN: &str = "bce_eyJ3cyI6InNhbGVzIiwiZmlsZSI6ImEucGJpeCJ9.c2ln";

/// The first byte cuts the event stream into chunks; the rest is an answer, a request or a stream.
pub fn viewer_answers(data: &[u8]) {
    use bicraft_ui::{control, remote};
    use bicraft_web::protocol as p;
    let (cut, body) = data
        .split_first()
        .map_or((1, data), |(c, b)| (usize::from(*c), b));
    let text = String::from_utf8_lossy(body);
    for status in [200, 400, 404, 503] {
        let _ = p::read_state(status, body).map(|snap| {
            let _ = (p::role(&snap), p::views_per_user(&snap), p::offered(&snap));
            assert!(remote::asset_ids(&snap).iter().all(|id| id.len() <= 64));
        });
        let _ = p::read_interaction(status, body).map(|r| p::offered(&r));
        let _ = p::opened(status, body);
        if let Ok(v) = p::read_session(status, body) {
            let _ = (p::close_url("/", &v.cfg), p::url("/", &p::Route::State, &v.cfg));
        }
        let _ = remote::command_answer(status, body);
        let _ = remote::embed_answer(status, body);
    }
    for f in remote::read_files(body).unwrap_or_default() {
        assert!(
            p::file_url("ws", &f.path).is_some(),
            "a listed file has a URL: {}",
            f.path
        );
    }
    let _ = p::inline_snapshot(&text);
    if let Ok((seq, request, _)) = p::control_event(&text) {
        let _ = p::control_reply(seq, &control::ok(&request.id, Value::Null));
    }
    let _ = control::parse(body);
    let _ = bicraft_env::encode::unbase64(&text);
    let _ = p::embed_token(&text).as_deref().map(p::embed_scope);
    let _ = p::workspace_of(&text);
    let _ = p::file_url("ws", &text);
    let _ = p::renewal(
        EMBED_ORIGIN,
        &text,
        &p::embed_origins(&format!("{EMBED_ORIGIN} {text}")),
        Some(EMBED_TOKEN),
    );
    // the same events, however the network cuts the stream
    let whole = p::EventReader::default().push(body);
    let mut reader = p::EventReader::default();
    let cut: Vec<_> = body.chunks(cut.max(1)).flat_map(|c| reader.push(c)).collect();
    assert_eq!(cut, whole);
}

const CONTROLLER_CONFIG: &str = r#"{
        "image": "bicraft:test", "namespace": "bi", "defaultClass": "small",
        "classes": {
            "small": {"memoryLimitMiB": 448, "cpu": 1, "spillSize": "1Gi", "volumeSize": "1Gi", "maxVolumeSize": "5Gi"},
            "large": {"memoryLimitMiB": 8128, "cpu": 8, "memoryBudgetMiB": 4096, "aggregations": false,
                "spillSize": "20Gi", "volumeSize": "50Gi", "maxVolumeSize": "200Gi"}
        },
        "egressProfiles": {"databricks": {"cidrs": ["203.0.113.0/24"], "allowNetwork": true,
            "databricksSecret": {"name": "dbx", "key": "token"}}},
        "gatewayTrustedCidrs": ["10.244.0.5/32"],
        "publicUrl": "https://bi.example.com"
    }"#;

/// Three frames: a configuration (one of ours when it is refused), a workspace, a Deployment.
pub fn kube_objects(data: &[u8]) {
    static OURS: OnceLock<Option<bicraft_controller::Config>> = OnceLock::new();
    let ours = OURS.get_or_init(|| bicraft_controller::Config::from_json(CONTROLLER_CONFIG).ok());
    let Some(ours) = ours else { return };
    use bicraft_controller::{Config, Controller, FakeKube, Kube, Resource, config};
    use std::sync::Arc;
    let f = frames(data, 3);
    let text = |i: usize| String::from_utf8_lossy(f[i]);
    let cfg = Config::from_json(&text(0)).unwrap_or_else(|_| ours.clone());
    let _ = config::quantity_bytes(&text(0));
    let kube = Arc::new(FakeKube::new());
    let read = |i: usize| serde_json::from_str::<Value>(&text(i)).unwrap_or(Value::Null);
    for (r, v) in [(Resource::Workspace, read(1)), (Resource::Deployment, read(2))] {
        // a list, as the cluster answers with one, or one object
        let items = v.get("items").and_then(Value::as_array).cloned();
        for o in items.unwrap_or_else(|| vec![v]) {
            let _ = kube.create(r, &o);
        }
    }
    let ctl = Controller::new(cfg, kube.clone(), vec!["10.0.0.9/32".into()]);
    let now = std::time::Instant::now();
    let first = ctl.reconcile_all(now, 1_793_059_200);
    // what the controller wrote in the first pass is what it reads in the second
    if let (Ok(first), Ok(second)) = (first, ctl.reconcile_all(now, 1_793_059_200)) {
        assert_eq!(first.workspaces, second.workspaces);
        assert_eq!(second.applied, 0, "nothing changed since the first pass");
    }
}
