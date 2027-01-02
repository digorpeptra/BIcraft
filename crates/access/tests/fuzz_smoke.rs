//! Stable-Rust fuzz smoke test of the Access reader (docs/dev/checks.md, "The smoke tests"): random bytes, random pages
//! behind a real header, and the fixture databases with bytes changed or cut, never panic, and
//! what reads stays within the caps.

use bicraft_access::{Caps, Database};

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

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
    let pages = |rng: &mut smoke::Rng| {
        let len = rng.below(12) * PAGE + rng.below(64);
        // every other time behind a real header, so the catalog and pages are read
        let head: &[u8] = if rng.below(2) == 0 { &[] } else { &header };
        let mut data = head.to_vec();
        data.extend((0..len).map(|_| rng.next() as u8));
        data
    };
    smoke::run_made("access_random", &[Vec::new()], 960, pages, |data| {
        read_all(data);
        bicraft_access::fuzz(data);
    });
}

#[test]
fn mutated_files_never_panic() {
    let seeds = ["items.mdb", "items.accdb"].map(|name| {
        let good = fixture(name);
        assert!(Database::open(&good, &Caps::default()).is_ok());
        good
    });
    // the pages the reader reads: data, table definitions, usage maps
    let read_pages = seeds.each_ref().map(|good| -> Vec<usize> {
        (1..good.len() / PAGE)
            .filter(|p| matches!(good[p * PAGE], 1 | 2 | 5))
            .collect()
    });
    let change = |rng: &mut smoke::Rng| {
        let file = rng.below(seeds.len());
        let mut bytes = seeds[file].clone();
        for _ in 0..1 + rng.below(4) {
            let page = read_pages[file][rng.below(read_pages[file].len())];
            // half the changes in a page's first 512 bytes: its header, row locations and
            // column descriptors
            let span = if rng.below(2) == 0 { 512 } else { PAGE };
            bytes[page * PAGE + rng.below(span)] = rng.next() as u8;
        }
        if rng.below(2) == 0 {
            bytes.truncate(rng.below(bytes.len() + 1));
        }
        bytes
    };
    smoke::run_made("access_read", &seeds, 8_000, change, read_all);
}

/// A byte of a data page to change: mostly inside a row (its null mask, its fixed part, any of
/// its bytes), so rows keep their place and their values change.
fn row_byte(page: &[u8], rng: &mut smoke::Rng) -> usize {
    let count = u16::from_le_bytes([page[12], page[13]]) as usize;
    if count == 0 || rng.below(8) == 0 {
        return rng.below(PAGE);
    }
    let r = rng.below(count);
    let loc = |i: usize| (u16::from_le_bytes([page[14 + 2 * i], page[15 + 2 * i]]) & 0x1FFF) as usize;
    let start = loc(r);
    let end = if r == 0 { PAGE } else { loc(r - 1) };
    if start >= end || end > PAGE {
        return start.min(PAGE - 1);
    }
    let len = end - start;
    match rng.below(3) {
        0 => end - 1,
        1 => start + rng.below(len.min(24)),
        _ => start + rng.below(len),
    }
}

/// The rows of `MSysQueries` changed at random (attribute codes, flags, names, expressions,
/// lengths): listing, rebuilding the SQL and running every saved query never panics.
#[test]
fn hostile_saved_query_rows_never_panic() {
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
        let change = |rng: &mut smoke::Rng| {
            let mut bytes = good.clone();
            for _ in 0..1 + rng.below(4) {
                let page = rows[rng.below(rows.len())];
                let at = page * PAGE + row_byte(&good[page * PAGE..(page + 1) * PAGE], rng);
                bytes[at] = rng.next() as u8;
            }
            bytes
        };
        let target = format!("access_queries_{}", name.replace('.', "_"));
        smoke::run_made(&target, std::slice::from_ref(&good), 600, change, |bytes| {
            let Ok(db) = Database::open(bytes, &caps()) else {
                return;
            };
            let Ok(objects) = db.objects() else {
                return;
            };
            for o in &objects {
                let _ = db.query_sql(o);
                if let Ok(t) = db.read(o) {
                    assert!(t.rows.len() <= 1000);
                    assert!(t.rows.iter().all(|r| r.len() == t.columns.len()));
                }
            }
        });
    }
}
