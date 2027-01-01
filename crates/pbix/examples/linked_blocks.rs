//! A PBIX written again with its engine file compressed as Desktop compresses it: one session, whose blocks read
//! those before them ([`CompressionMode::Exact`]). To time how such a file opens (G852, docs/gaps-open.md); the data is
//! the same byte for byte.
//!
//! Role: write pbix (oracle)
//!
//! usage: cargo run --release -p bicraft-pbix --example linked_blocks -- IN.pbix OUT.pbix

use std::path::Path;

use bicraft_opc::Package;
use bicraft_xpress9::datamodel::compress_with_plan;
use bicraft_xpress9::{CompressionMode, FramingPlan, decompress_datamodel};

const PART: &str = "DataModel";
/// The largest backup read.
const MOST: usize = 8 << 30;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [from, to] = args.as_slice() else {
        return Err("usage: linked_blocks IN.pbix OUT.pbix".into());
    };
    let mut package = Package::open(Path::new(from))?;
    let backup = decompress_datamodel(&package.require(PART)?.bytes()?, MOST)?;
    let plan = FramingPlan::new(None).with_mode(CompressionMode::Exact);
    let part = compress_with_plan(&backup, &plan)?;
    println!("{} bytes of {}", part.len(), backup.len());
    package.put(PART, part, true);
    std::fs::write(to, package.to_bytes()?)?;
    Ok(())
}
