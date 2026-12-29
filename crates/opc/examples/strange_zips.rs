//! Archives at each limit of the ZIP writer, for programs that are not ours to read
//! (`oracles/files-others-open`): `cargo run --release -p bicraft-opc --example strange_zips -- DIR SEED [--huge]`.
//! `--huge` adds the archives past 2 and 4 GiB (some 9 GiB of disk and of memory).

use std::path::Path;

use bicraft_opc::{Package, WriteOptions};

/// Texts that deflate as a worksheet's do: numbers between tags, long for a while, then short.
fn texts(seed: &mut u64, len: usize) -> Vec<u8> {
    let mut out = String::with_capacity(len + 32);
    let (mut left, mut most) = (0, 10);
    while out.len() < len {
        if left == 0 {
            left = *seed % 9_000;
            most = 10u64.pow((*seed >> 40) as u32 % 18 + 1);
        }
        left = left.saturating_sub(1);
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        out.push_str(&format!("<v>{}</v>", *seed % most));
    }
    out.truncate(len);
    out.into_bytes()
}

fn write(dir: &Path, name: &str, pkg: &Package, opts: WriteOptions) -> Result<(), String> {
    let file = std::fs::File::create(dir.join(name)).map_err(|e| e.to_string())?;
    pkg.write_with(std::io::BufWriter::new(file), &opts)
        .map_err(|e| format!("{name}: {e}"))?;
    println!("{name}");
    Ok(())
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or("a folder to write in")?;
    let dir = Path::new(&dir);
    let mut seed: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1) | 1;
    let huge = args.next().as_deref() == Some("--huge");
    let plain = WriteOptions::default();
    let parallel = WriteOptions {
        parallel: true,
        ..plain
    };
    let zip64 = WriteOptions {
        force_zip64: true,
        ..plain
    };
    // sizes on each side of a buffer and of a piece
    for size in [0, 1, 1 << 15, 1 << 16, 1 << 20, 1 << 21, 5 << 20] {
        for delta in [-1i64, 0, 1, 777] {
            let Ok(len) = usize::try_from(size + delta) else {
                continue;
            };
            let mut pkg = Package::default();
            pkg.put("deflated.xml", texts(&mut seed, len), false);
            pkg.put("stored.bin", texts(&mut seed, len), true);
            write(dir, &format!("size-{len}.zip"), &pkg, plain)?;
            write(dir, &format!("size-{len}-pieces.zip"), &pkg, parallel)?;
        }
    }
    // enough pieces for the rare one that ends just after a block of the deflater: some 2 in 1,000 (G1080)
    for n in 0..8 {
        let mut pkg = Package::default();
        pkg.put("many.xml", texts(&mut seed, 160 << 20), false);
        write(dir, &format!("many-{n}.zip"), &pkg, parallel)?;
    }
    let mut pkg = Package::default();
    for name in ["Été/漢字 😀.json", "a b/c&d.xml", &"n".repeat(200), "empty"] {
        let len = if name == "empty" { 0 } else { 70_000 };
        pkg.put(name, texts(&mut seed, len), false);
    }
    write(dir, "names.zip", &pkg, plain)?;
    write(dir, "names-zip64.zip", &pkg, zip64)?;
    for count in [65_534usize, 65_535, 65_536] {
        let parts = (0..count)
            .map(|i| bicraft_opc::Part::new(format!("p/{i}.txt"), i.to_string().into_bytes(), i % 2 == 0))
            .collect();
        let pkg = Package { parts };
        write(dir, &format!("parts-{count}.zip"), &pkg, plain)?;
    }
    if huge {
        let big = |n: usize| {
            let mut v = vec![0u8; n];
            for (i, b) in v.iter_mut().enumerate().step_by(4099) {
                *b = i.to_le_bytes()[1];
            }
            v
        };
        for (name, len) in [
            ("2gib", (1usize << 31) + 1),
            ("4gib-1", (1 << 32) - 1),
            ("4gib", (1 << 32) + 1),
        ] {
            for stored in [true, false] {
                let mut pkg = Package::default();
                pkg.put("big.bin", big(len), stored);
                pkg.put("after.txt", b"after".to_vec(), false);
                let how = if stored { "stored" } else { "deflated" };
                write(
                    dir,
                    &format!("huge-{name}-{how}.zip"),
                    &pkg,
                    if stored { plain } else { parallel },
                )?;
            }
        }
    }
    Ok(())
}
