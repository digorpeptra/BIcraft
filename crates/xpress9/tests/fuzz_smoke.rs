//! Fuzz smoke test (M7.3): mutated XPress9 streams and `DataModel` parts must give `Err` or bytes,
//! never a panic, a hang or an unbounded allocation. Mirrors the `xpress9_decompress` and
//! `xpress9_datamodel` cargo-fuzz targets (docs/dev/checks.md, "The smoke tests"), and runs the body of
//! `xpress9_blocks`.

use std::path::PathBuf;

use bicraft_xpress9::{
    EncoderParams, RangedDataModel, compress, compress_datamodel, decompress, decompress_datamodel,
    decompress_datamodel_reference, decompress_reference, verify_datamodel,
};

/// Output cap for one fuzzed stream (the expected length comes from the input).
const MAX_STREAM: usize = 1 << 22;
/// Output cap for one fuzzed `DataModel` part.
const MAX_DATAMODEL: usize = 1 << 24;

fn vectors() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("vectors")
}

/// `(name, kind, uncompressed size)` from the vector manifest.
fn manifest() -> Vec<(String, String, usize)> {
    let text = std::fs::read_to_string(vectors().join("manifest.txt")).unwrap();
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f[0].to_string(), f[1].to_string(), f[3].parse().unwrap())
        })
        .collect()
}

fn sample(len: usize, salt: u32) -> Vec<u8> {
    (0..len as u32)
        .map(|i| match (i / 97 + salt) % 3 {
            0 => b"BIcraft, "[(i % 9) as usize],
            1 => (i.wrapping_mul(2_654_435_761) >> 24) as u8,
            _ => 0,
        })
        .collect()
}

/// Input layout shared with the fuzz target: u32 LE expected length, then the stream.
fn stream_input(expected: usize, stream: &[u8]) -> Vec<u8> {
    let mut v = (expected as u32).to_le_bytes().to_vec();
    v.extend_from_slice(stream);
    v
}

fn run_stream(data: &[u8]) {
    let Some((len, stream)) = data.split_first_chunk::<4>() else {
        return;
    };
    let expected = (u32::from_le_bytes(*len) as usize).min(MAX_STREAM);
    let fast = decompress(stream, expected);
    if let Ok(out) = &fast {
        assert_eq!(out.len(), expected);
    }
    // the fast decoder gives the reference decoder's bytes and errors
    assert!(
        fast == decompress_reference(stream, expected),
        "fast and reference decoders differ"
    );
}

#[test]
fn xpress9_decompress() {
    let mut seeds = Vec::new();
    for (name, kind, size) in manifest() {
        if kind == "stream" && size <= 70_000 {
            let bytes = std::fs::read(vectors().join(format!("{name}.x9"))).unwrap();
            seeds.push(stream_input(size, &bytes));
        }
    }
    for (len, salt) in [(0, 0), (1, 1), (300, 2), (5000, 3)] {
        let input = sample(len, salt);
        let small = EncoderParams {
            window_size_log2: 16,
            ..EncoderParams::default()
        };
        seeds.push(stream_input(len, &compress(&input, &small).unwrap()));
    }
    smoke::run("xpress9_decompress", &seeds, &[], 10000, run_stream);
}

fn run_datamodel(data: &[u8]) {
    let _ = bicraft_xpress9::inspect_datamodel(data);
    let _ = bicraft_xpress9::datamodel::detect_layout(data);
    let fast = decompress_datamodel(data, MAX_DATAMODEL);
    if let Ok(out) = &fast {
        assert!(out.len() <= MAX_DATAMODEL);
        assert!(
            verify_datamodel(data, out) == Ok(true),
            "verify rejects the decoded bytes"
        );
    }
    // read by ranges, as a file is opened: the same bytes, or an error
    if let Ok(ranged) = RangedDataModel::new(data)
        && ranged.len() <= MAX_DATAMODEL
    {
        let third = ranged.len() / 3;
        let _ = ranged.read(third..third * 2);
        if let Ok(all) = ranged.read(0..ranged.len()) {
            assert!(
                fast.as_ref() == Ok(&all),
                "a range is not the bytes decoded whole"
            );
        }
    }
    assert!(
        fast == decompress_datamodel_reference(data, MAX_DATAMODEL),
        "fast and reference decoders differ"
    );
}

#[test]
fn xpress9_datamodel() {
    let mut seeds = Vec::new();
    for (name, kind, _) in manifest() {
        if kind != "stream" {
            seeds.push(std::fs::read(vectors().join(format!("{name}.x9"))).unwrap());
        }
    }
    for (len, salt) in [(0, 4), (100, 5), (9000, 6)] {
        seeds.push(compress_datamodel(&sample(len, salt), None).unwrap());
    }
    // An uncompressed (plain ABF) part.
    seeds.push(sample(4096, 7));
    smoke::run("xpress9_datamodel", &seeds, &[], 8000, run_datamodel);
}

/// The same with every header's CRC-32 made right, on the blocks this version writes.
#[test]
fn xpress9_blocks() {
    smoke::run("xpress9_blocks", &blocks::seeds(), &[], 1500, blocks::exercise);
}

#[path = "../../../testsupport/xpress9_blocks.rs"]
mod blocks;
#[path = "../../../testsupport/smoke.rs"]
mod smoke;
