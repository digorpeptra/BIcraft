//! Stable-Rust fuzz smoke test of the Access reader (docs/dev/checks.md, "The smoke tests"): random bytes, random pages
//! behind a real header, and the fixture databases with bytes changed or cut, never panic, and
//! what reads stays within the caps.

use bicraft_access::{Caps, Database};

fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn fixture(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    std::fs::read(path).unwrap()
}

const PAGE: usize = 4096;

fn caps() -> Caps {
    Caps {
        max_rows: 1000,
        max_value_bytes: 1 << 16,
        max_total_bytes: 1 << 20,
    }
}

/// Reads everything, checking the caps hold.
fn read_all(data: &[u8]) {
    let Ok(db) = Database::open(data, &caps()) else {
        return;
    };
    let Ok(objects) = db.objects() else {
        return;
    };
    for o in objects.iter().take(64) {
        if let Ok(t) = db.read(o) {
            assert!(t.rows.len() <= 1000);
            assert!(t.rows.iter().all(|r| r.len() == t.columns.len()));
        }
    }
}

#[test]
fn random_inputs_never_panic() {
    let header = fixture("items.mdb")[..PAGE].to_vec();
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    for pages in 0..12 {
        for _ in 0..40 {
            let random: Vec<u8> = (0..pages * PAGE + (xorshift(&mut state) % 64) as usize)
                .map(|_| (xorshift(&mut state) >> 24) as u8)
                .collect();
            bicraft_access::fuzz(&random);
            // behind a real header, so the catalog and pages are read
            let mut data = header.clone();
            data.extend_from_slice(&random);
            read_all(&data);
            bicraft_access::fuzz(&data);
        }
    }
}

#[test]
fn mutated_files_never_panic() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    for name in ["items.mdb", "items.accdb"] {
        let good = fixture(name);
        assert!(Database::open(&good, &Caps::default()).is_ok());
        // the pages the reader reads: data, table definitions, usage maps
        let read_pages: Vec<usize> = (1..good.len() / PAGE)
            .filter(|p| matches!(good[p * PAGE], 1 | 2 | 5))
            .collect();
        for _ in 0..2000 {
            let mut bytes = good.clone();
            for _ in 0..1 + xorshift(&mut state) % 4 {
                let page = read_pages[(xorshift(&mut state) as usize) % read_pages.len()];
                // half the changes in a page's first 512 bytes: its header, row locations and
                // column descriptors
                let span = if xorshift(&mut state).is_multiple_of(2) {
                    512
                } else {
                    PAGE
                };
                let at = page * PAGE + (xorshift(&mut state) as usize) % span;
                bytes[at] = (xorshift(&mut state) >> 40) as u8;
            }
            let cut = (xorshift(&mut state) as usize) % (bytes.len() + 1);
            for input in [&bytes[..], &bytes[..cut]] {
                read_all(input);
            }
        }
    }
}

/// A byte of a data page to change: mostly inside a row (its null mask, its fixed part, any of
/// its bytes), so rows keep their place and their values change.
fn row_byte(page: &[u8], state: &mut u64) -> usize {
    let count = u16::from_le_bytes([page[12], page[13]]) as usize;
    if count == 0 || xorshift(state).is_multiple_of(8) {
        return (xorshift(state) as usize) % PAGE;
    }
    let r = (xorshift(state) as usize) % count;
    let loc = |i: usize| (u16::from_le_bytes([page[14 + 2 * i], page[15 + 2 * i]]) & 0x1FFF) as usize;
    let start = loc(r);
    let end = if r == 0 { PAGE } else { loc(r - 1) };
    if start >= end || end > PAGE {
        return start.min(PAGE - 1);
    }
    let len = end - start;
    match xorshift(state) % 3 {
        0 => end - 1,
        1 => start + (xorshift(state) as usize) % len.min(24),
        _ => start + (xorshift(state) as usize) % len,
    }
}

/// The rows of `MSysQueries` changed at random (attribute codes, flags, names, expressions,
/// lengths): listing, rebuilding the SQL and running every saved query never panics.
#[test]
fn hostile_saved_query_rows_never_panic() {
    let mut state = 0xD1B5_4A32_D192_ED03u64;
    for name in ["items.mdb", "items.accdb"] {
        let good = fixture(name);
        // MSysQueries' definition: the table definition page naming its columns `Attribute` and
        // `Name1` (MSysObjects shares others)
        let utf16 = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let names = [utf16("Attribute"), utf16("Name1")];
        let def = (1..good.len() / PAGE)
            .find(|p| {
                let page = &good[p * PAGE..(p + 1) * PAGE];
                page[0] == 2
                    && names
                        .iter()
                        .all(|n| page.windows(n.len()).any(|w| w == n.as_slice()))
            })
            .unwrap() as u32;
        let rows: Vec<usize> = (1..good.len() / PAGE)
            .filter(|p| good[p * PAGE] == 1 && good[p * PAGE + 4..p * PAGE + 8] == def.to_le_bytes())
            .collect();
        assert!(!rows.is_empty(), "{name}: the pages of MSysQueries");
        // unchanged, the queries run
        let db = Database::open(&good, &caps()).unwrap();
        let objects = db.objects().unwrap();
        let big = objects.iter().find(|o| o.name == "BigItems").unwrap();
        assert!(db.read(big).is_ok() && db.query_sql(big).is_ok(), "{name}");
        for _ in 0..600 {
            let mut bytes = good.clone();
            for _ in 0..1 + xorshift(&mut state) % 4 {
                let page = rows[(xorshift(&mut state) as usize) % rows.len()];
                let at = page * PAGE + row_byte(&good[page * PAGE..(page + 1) * PAGE], &mut state);
                bytes[at] = (xorshift(&mut state) >> 40) as u8;
            }
            let Ok(db) = Database::open(&bytes, &caps()) else {
                continue;
            };
            let Ok(objects) = db.objects() else {
                continue;
            };
            for o in &objects {
                let _ = db.query_sql(o);
                if let Ok(t) = db.read(o) {
                    assert!(t.rows.len() <= 1000);
                    assert!(t.rows.iter().all(|r| r.len() == t.columns.len()));
                }
            }
        }
    }
}
