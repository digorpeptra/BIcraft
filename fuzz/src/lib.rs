//! What each cargo-fuzz target does with its input. The stable-Rust smoke tests
//! (`crates/*/tests/fuzz_smoke.rs`) run the same logic and the same input encodings, so a
//! reproducer found here replays there with `BICRAFT_FUZZ_REPLAY=<file>` (see docs/fuzzing.md).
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
        && m.conflicts.is_empty()
        && let Err(e) = bicraft_tmdl::parse("x.tmdl", &m.text)
    {
        panic!("a clean merge must parse: {e}");
    }
}

pub fn json_merge(data: &[u8]) {
    let [b, o, t] = three_texts(data);
    let valid = [&b, &o, &t]
        .iter()
        .all(|t| serde_json::from_str::<Value>(t).is_ok());
    if let Ok(m) = bicraft_diff::merge::merge_json(&b, &o, &t)
        && valid
        && let Err(e) = serde_json::from_str::<Value>(&m.text)
    {
        panic!("a merge must be JSON: {e}");
    }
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

/// The engine's readers of `file.open` (M11.36): the first frame picks the reader, the second
/// is the file, the third a Dataflow's M document (as `crates/engine/tests/fuzz_smoke.rs`).
pub fn import_readers(data: &[u8]) {
    use bicraft_engine::readers::{Kind, read_bytes};
    let f = frames(data, 3);
    let (Some(pick), Some(body), Some(doc)) = (f.first(), f.get(1), f.get(2)) else {
        return;
    };
    let kind = match pick.first().copied().unwrap_or(0) % 6 {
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
                                Ok(Row::Values(_) | Row::Skip) if fd.rest() > 0 => {}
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
            let _ = odata::base64(s);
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
    let limits = Limits {
        max_millis: 5_000,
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

/// The workspace sandbox the extracted names resolve in: an empty folder made once.
fn zip_root() -> Option<&'static bicraft_engine::ServerConfig> {
    static ROOT: OnceLock<Option<bicraft_engine::ServerConfig>> = OnceLock::new();
    ROOT.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("bicraft-fuzz-zip-{}", std::process::id()));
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
