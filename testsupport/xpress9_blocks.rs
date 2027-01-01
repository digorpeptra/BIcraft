//! The blocks of a `DataModel` whose headers pass their checks whatever was changed in them: the body of the
//! `xpress9_blocks` cargo-fuzz target and of its smoke test (docs/dev/checks.md, "Fuzzing"), and its seeds.
//!
//! XPress9 checks a block's header alone, so a changed header stops at its CRC-32 and nothing past it is tried. Here
//! the CRC-32 of every header is made right first: sizes, table lengths, flags and numbers that lie reach the
//! decoders, with the checksums that blocks say of their bytes and the blocks read at once.
//!
//! Input: a `DataModel` part, chunks of any size.

use bicraft_xpress9::datamodel::{BANNER_SIZE, compress_with_plan};
use bicraft_xpress9::{
    BLOCK_HEADER_SIZE, Error, FramingPlan, PartReader, PartSource, RangedDataModel, XPRESS9_MAGIC,
    decompress_datamodel_reference, decompress_datamodel_with, verify_datamodel, xpress9_crc32,
};

/// Output cap: the seeds decode to 300 KB at most.
const MOST: usize = 1 << 22;

/// Makes right the CRC-32 of whatever has the first bytes of a header.
pub fn repair(part: &mut [u8]) {
    let magic = XPRESS9_MAGIC.to_le_bytes();
    let mut at = 0;
    while at + BLOCK_HEADER_SIZE <= part.len() {
        if part[at..].starts_with(&magic) {
            let crc = xpress9_crc32(&part[at..at + 28], 0);
            part[at + 28..at + 32].copy_from_slice(&crc.to_le_bytes());
            at += BLOCK_HEADER_SIZE;
        } else {
            at += 1;
        }
    }
}

/// A part whose source says where its chunks are.
struct Told<'a>(&'a [u8], Vec<u8>);

impl PartSource for Told<'_> {
    fn size(&self) -> usize {
        self.0.len()
    }

    fn reader(&self) -> Result<Box<dyn PartReader + '_>, Error> {
        self.0.reader()
    }

    fn heads(&self) -> Option<Vec<u8>> {
        Some(self.1.clone())
    }
}

/// Every way to read the part gives the bytes the decoder ported from upstream does, or an error.
pub fn exercise(data: &[u8]) {
    let mut part = data.to_vec();
    repair(&mut part);
    let part = part.as_slice();
    let whole = decompress_datamodel_reference(part, MOST);
    for threads in [1, 3] {
        assert!(
            decompress_datamodel_with(part, MOST, threads) == whole,
            "the decoders differ on {threads} threads"
        );
    }
    if let Ok(whole) = &whole {
        assert!(verify_datamodel(part, whole) == Ok(true), "verify differs");
    }
    let Ok(ranged) = RangedDataModel::new(part) else {
        return;
    };
    let len = ranged.len();
    if len > MOST {
        return;
    }
    // (places drawn from the part itself)
    let drawn = |i: usize| part.iter().skip(i).step_by(7).take(4);
    let at = |i: usize| drawn(i).fold(0usize, |n, b| n << 8 | usize::from(*b)) % (len + 1);
    let ahead = ranged.decode_ahead(&[at(0)..len, 0..at(1)]);
    for i in 0..6 {
        let (a, b) = (at(2 * i), at(2 * i + 1));
        let range = a.min(b)..a.max(b);
        if let Ok(bytes) = ranged.read(range.clone())
            && let Ok(whole) = &whole
        {
            assert!(whole.get(range) == Some(&bytes[..]), "a range differs");
        }
    }
    ranged.read_ahead(ahead);
    if let Ok(all) = ranged.read(0..len) {
        assert!(whole.as_ref() == Ok(&all), "the ranges are not the whole");
    }
    // places of chunks that lie, their headers right or not, are an error or change nothing
    let mut heads = ranged.heads().to_vec();
    for i in 12..15 {
        let place = at(i) % heads.len().max(1);
        if let Some(byte) = heads.get_mut(place) {
            *byte ^= 1 << (i % 8);
        }
    }
    repair(&mut heads);
    if let Ok(told) = RangedDataModel::new(Told(part, heads))
        && let Ok(all) = told.read(0..told.len().min(MOST))
    {
        assert!(whole.as_ref() == Ok(&all), "wrong heads give other bytes");
    }
}

/// Bytes of which `noise` in 256 are drawn, the others a short text again and again.
pub fn drawn(len: usize, noise: u64, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    let next = |i: usize| {
        x = x
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x1405_7B7E_F767_814F);
        let (pick, byte) = (x >> 40 & 255, (x >> 48) as u8);
        if pick < noise { byte } else { b"a row; "[i % 7] }
    };
    (0..len).map(next).collect()
}

/// Parts as `Fast` writes them, small enough to be changed often: each says its checksum.
pub fn seeds() -> Vec<Vec<u8>> {
    let part = |bytes: &[u8], chunk_size: usize| {
        let plan = FramingPlan {
            chunk_size,
            ..FramingPlan::new(None)
        };
        compress_with_plan(bytes, &plan).unwrap()
    };
    let chunk = FramingPlan::new(None).chunk_size;
    let mut seeds = vec![
        part(&drawn(1, 0, 1), chunk),
        part(&drawn(5_000, 20, 2), chunk),
        part(&drawn(40_000, 90, 3), chunk),
        // literals of eight bits each, from 64 KiB on
        part(&drawn(65_536, 256, 4), chunk),
        part(&drawn(66_001, 250, 5), chunk),
        // chunks that lead back to the one before
        part(&drawn(12_000, 40, 6), 4_096),
    ];
    // two chunks, one of each form, as one session
    let (a, b) = (drawn(chunk, 0, 7), drawn(65_600, 256, 8));
    seeds.push(part(&[a, b].concat(), chunk));
    // blocks that say how many bytes they take in the part
    let small = FramingPlan::new(None).with_fine(Some(Vec::new()));
    seeds.push(compress_with_plan(&drawn(5_000, 20, 9), &small).unwrap());
    assert!(seeds.iter().all(|s| s.len() > BANNER_SIZE));
    seeds
}
