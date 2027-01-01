//! What of a backup is compressed in small blocks: a large dictionary, for a list of a hundred rows to decompress the
//! texts it shows and few others (docs/formats/xpress9.md §6.1.2).
//! Role: compress xpress9 (incremental)

use std::ops::Range;

use bicraft_abf::{FileEntry, FileKind};
use bicraft_xpress9::datamodel::{BANNER_SIZE, FINE_CHUNK_SIZE};

/// Bytes of a dictionary from which it is cut small.
const DICTIONARY_FROM: usize = 1 << 20;

/// A dictionary of which a small block takes less than one part in so many of its bytes stays whole. What compresses so well
/// does it by what came before, over 256 KiB away too: moments and labels much alike took up to two thirds more in small
/// blocks, where the dictionaries above it took less than 1 % more.
const REGULAR: usize = 3;

/// Whether files are written so: with `BICRAFT_SMALL_BLOCKS=1` alone, until Power BI Desktop was seen to open one (docs/gaps-open.md, G990).
fn asked() -> bool {
    bicraft_env::var("BICRAFT_SMALL_BLOCKS").is_ok_and(|v| v.trim() == "1")
}

/// [`ranges`], where files are written so.
pub(crate) fn of(
    files: &[FileEntry],
    read: impl Fn(Range<usize>) -> Option<Vec<u8>>,
) -> Option<Vec<Range<usize>>> {
    asked().then(|| ranges(files, read))
}

/// Those ranges of a backup that holds `files`, whose bytes `read` gives.
fn ranges(files: &[FileEntry], read: impl Fn(Range<usize>) -> Option<Vec<u8>>) -> Vec<Range<usize>> {
    let large = |f: &&FileEntry| f.kind == FileKind::Dictionary && f.stored_size >= DICTIONARY_FROM;
    let place = |f: &FileEntry| f.offset..f.offset.saturating_add(f.stored_size);
    // (a block of its middle speaks for it)
    let regular = |r: &Range<usize>| {
        let from = r.start.saturating_add(r.len() / 2);
        let block = read(from..from.saturating_add(FINE_CHUNK_SIZE).min(r.end))?;
        let small = bicraft_xpress9::compress_datamodel(&block, None).ok()?;
        Some(small.len().saturating_sub(BANNER_SIZE) < block.len() / REGULAR)
    };
    let places = files.iter().filter(large).map(place);
    places.filter(|r| regular(r) == Some(false)).collect()
}

/// Those of the backup `abf`; none when it does not read as one.
pub(crate) fn of_backup(abf: &[u8]) -> Option<Vec<Range<usize>>> {
    asked().then(|| ranges_of_backup(abf))
}

fn ranges_of_backup(abf: &[u8]) -> Vec<Range<usize>> {
    let read = |r: Range<usize>| abf.get(r).map(<[u8]>::to_vec);
    bicraft_abf::Abf::parse(abf).map_or_else(|_| Vec::new(), |a| ranges(a.files(), read))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A large dictionary of drawn numbers is cut; one of texts much alike, a short one and a column are not.
    #[test]
    fn large_dictionaries_that_are_not_regular_are_cut() {
        let mut seed = 5u64;
        let mut drawn = |n: usize| -> Vec<u8> {
            let mut next = || {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (seed >> 33) as u32
            };
            (0..n / 4).flat_map(|_| next().to_le_bytes()).collect()
        };
        let regular: Vec<u8> = (0..80_000)
            .flat_map(|i| format!("line {i:06} of a long list, alike ").into_bytes())
            .collect();
        let files = [
            ("A.tbl/1.prt/1.A.x.dictionary", drawn(2_400_000)),
            ("A.tbl/1.prt/1.A.y.dictionary", regular),
            ("A.tbl/1.prt/1.A.z.dictionary", drawn(500_000)),
            ("A.tbl/1.prt/1.A.x.0.idf", drawn(2_400_000)),
        ];
        let mut named: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
        named.push(("metadata.sqlitedb", b"none"));
        let abf = crate::synthetic::abf(&named).unwrap();
        let read = bicraft_abf::Abf::parse(&abf).unwrap();
        let first = read
            .files()
            .iter()
            .find(|f| f.path.ends_with("x.dictionary"))
            .unwrap();
        let place = first.offset..first.offset + first.stored_size;
        assert_eq!(ranges_of_backup(&abf), [place]);
    }
}
