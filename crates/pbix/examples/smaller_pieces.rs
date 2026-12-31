//! A trial (G852, docs/gaps-open.md): a PBIX written again with its engine file cut in pieces of
//! 256 KiB for the dictionaries and of 2 MiB for the rest, each compressed on its own and saying
//! its checksum. The data is the same byte for byte. With `BICRAFT_SMALL_BLOCKS=1` BIcraft writes small pieces eight by eight, in the
//! place of one of 2 MiB (docs/formats/xpress9.md §6.1.2).
//!
//! Role: write pbix (oracle)
//!
//! usage: cargo run -p bicraft-pbix --example smaller_pieces -- IN.pbix OUT.pbix

use std::path::Path;

use bicraft_abf::{Abf, FileKind};
use bicraft_opc::Package;
use bicraft_xpress9::{
    BLOCK_HEADER_SIZE, BlockHeader, FramingPlan, compress_datamodel, decompress_datamodel, xpress9_crc32,
};

const DICTIONARY: usize = 256 << 10;
const REST: usize = 2 << 20;
const PART: &str = "DataModel";
/// The largest backup read.
const MOST: usize = 1 << 30;

type Any = Box<dyn std::error::Error>;

fn main() -> Result<(), Any> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, to] = args.as_slice() else {
        return Err("usage: smaller_pieces IN.pbix OUT.pbix".into());
    };
    let mut package = Package::open(Path::new(from))?;
    let backup = decompress_datamodel(&package.require(PART)?.bytes()?, MOST)?;
    let pieces = pieces(&backup)?;
    let small = pieces.iter().filter(|p| p.2).count();
    let part = write(&backup, &pieces)?;
    if decompress_datamodel(&part, MOST)? != backup {
        return Err("the new part does not decode to the same backup".into());
    }
    println!(
        "{} pieces, {small} of them of dictionaries; {} bytes of {}",
        pieces.len(),
        part.len(),
        backup.len()
    );
    package.put(PART, part, true);
    std::fs::write(to, package.to_bytes()?)?;
    Ok(())
}

/// Where each piece starts and ends, and whether it is of a dictionary; none holds bytes of both.
fn pieces(backup: &[u8]) -> Result<Vec<(usize, usize, bool)>, Any> {
    let abf = Abf::parse(backup)?;
    let mut dictionaries: Vec<(usize, usize)> = abf
        .files()
        .iter()
        .filter(|f| f.kind == FileKind::Dictionary)
        .map(|f| (f.offset, f.offset + f.stored_size))
        .collect();
    dictionaries.sort_unstable();
    let mut out = Vec::new();
    let mut at = 0;
    let mut cut = |from: usize, to: usize, most: usize, dictionary: bool| {
        let mut start = from;
        while start < to {
            let end = (start + most).min(to);
            out.push((start, end, dictionary));
            start = end;
        }
    };
    for (start, end) in dictionaries {
        cut(at, start, REST, false);
        cut(start, end, DICTIONARY, true);
        at = end;
    }
    cut(at, backup.len(), REST, false);
    Ok(out)
}

/// The part: the banner, then the envelope of each piece compressed as a part of its own, their
/// blocks numbered as those of one session.
fn write(backup: &[u8], pieces: &[(usize, usize, bool)]) -> Result<Vec<u8>, Any> {
    let banner = FramingPlan::new(None).banner;
    let mut out = banner.clone();
    let mut signature: Option<[u8; 4]> = None;
    let mut next = 0u32;
    for &(start, end, _) in pieces {
        let alone = compress_datamodel(backup.get(start..end).ok_or("a piece is outside")?, None)?;
        let mut piece = alone.get(banner.len()..).ok_or("no piece")?.to_vec();
        let mut at = 8;
        while at < piece.len() {
            let block = piece.get_mut(at..).ok_or("no block")?;
            let size = BlockHeader::parse(block)?.block_size();
            let header = block.get_mut(..BLOCK_HEADER_SIZE).ok_or("no header")?;
            let own: [u8; 4] = header.get(20..24).ok_or("no signature")?.try_into()?;
            header[20..24].copy_from_slice(signature.get_or_insert(own));
            header[24..28].copy_from_slice(&next.to_le_bytes());
            let crc = xpress9_crc32(&header[..28], 0);
            header[28..32].copy_from_slice(&crc.to_le_bytes());
            next += 1;
            at += size;
        }
        out.extend_from_slice(&piece);
    }
    Ok(out)
}
