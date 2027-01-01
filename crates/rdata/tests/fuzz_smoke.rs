//! Stable-Rust fuzz smoke test of the R data reader (docs/dev/checks.md, "The smoke tests"): random bytes behind real
//! headers, and the fixture files (decompressed and as they are) with bytes changed or cut,
//! never panic, and what reads stays within the caps.

use bicraft_rdata::{Caps, ColumnData, read};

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

fn caps() -> Caps {
    Caps {
        max_bytes: 1 << 20,
        max_rows: 1000,
        max_depth: 64,
    }
}

/// Reads a file, checking the caps hold.
fn read_all(data: &[u8]) {
    bicraft_rdata::fuzz(data);
    let Ok(file) = read(data, &caps()) else {
        return;
    };
    for entry in &file.frames {
        if let Ok(f) = &entry.frame {
            assert!(f.rows <= 1000);
            for c in &f.columns {
                assert!(matches!(c.data, ColumnData::Error(_)) || c.data.count() == Some(f.rows));
            }
        }
    }
}

#[test]
fn random_inputs_never_panic() {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let heads: [&[u8]; 4] = [
        b"",
        b"RDX3\nX\n\x00\x00\x00\x03\x00\x04\x02\x01\x00\x03\x05\x00\x00\x00\x00\x05UTF-8",
        b"RDX2\nX\n\x00\x00\x00\x02\x00\x04\x02\x01\x00\x02\x03\x00",
        b"X\n\x00\x00\x00\x02\x00\x04\x02\x01\x00\x02\x03\x00",
    ];
    for head in heads {
        for len in 0..200 {
            let mut data = head.to_vec();
            // random item types and lengths: mostly small numbers, so items nest and lengths fit
            for _ in 0..len / 4 {
                let r = xorshift(&mut state);
                let word: u32 = match r % 4 {
                    0 => (r >> 8) as u32 % 26,
                    1 => 238 + (r >> 8) as u32 % 18,
                    2 => ((r >> 8) as u32 % 26) | (1 << 9) | (1 << 10),
                    _ => (r >> 32) as u32,
                };
                data.extend_from_slice(&word.to_be_bytes());
            }
            read_all(&data);
        }
    }
}

#[test]
fn mutated_files_never_panic() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    // the version 2 file is not compressed: its items are changed directly
    for name in ["frames-v2.rda", "frames.rda", "people.rds"] {
        let good = fixture(name);
        assert!(read(&good, &Caps::default()).is_ok(), "{name}");
        for _ in 0..3000 {
            let mut bytes = good.clone();
            for _ in 0..1 + xorshift(&mut state) % 4 {
                let at = (xorshift(&mut state) as usize) % bytes.len();
                bytes[at] = (xorshift(&mut state) >> 40) as u8;
            }
            let cut = (xorshift(&mut state) as usize) % (bytes.len() + 1);
            read_all(&bytes);
            read_all(&bytes[..cut]);
        }
    }
}
