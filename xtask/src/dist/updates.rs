//! What lets an AppImage be brought up to date by downloading only what changed (G163).
//!
//! Role: write cache-file (cli)
//!
//! The AppImage says in its section `.upd_info` where the next version is described (AppImage
//! specification, "Update information"): a `.zsync` file beside the AppImage of the latest release. That file
//! holds the two sums of each block, by which an update tool finds in the file the user has the blocks it
//! need not download (the zsync technical paper, zsync.moria.org.uk/paper). Written with `cargo xtask dist
//! --updates` only: an AppImage that names a file no release holds would offer updates that fail.

use md4::{Digest as _, Md4};

use super::glibc::{place, u32_at};

/// Bytes of a block.
const BLOCK: usize = 4096;

/// What the section says, read by AppImage's update tools: the releases of the public repository, the
/// latest one, and the name its file follows.
pub(super) fn information() -> Result<String, String> {
    let repository = env!("CARGO_PKG_REPOSITORY");
    let (owner, name) = repository
        .trim_end_matches('/')
        .strip_prefix("https://github.com/")
        .and_then(|r| r.split_once('/'))
        .ok_or_else(|| format!("appimage: no release page at {repository}"))?;
    Ok(format!(
        "gh-releases-zsync|{owner}|{name}|latest|{}.zsync",
        super::appimage::file_name("*")
    ))
}

/// Writes `information` in the section that the runtime keeps for it.
pub(super) fn inform(runtime: &mut [u8], information: &str) -> Result<(), String> {
    let at = section(runtime, ".upd_info").ok_or("appimage: the runtime has no section .upd_info")?;
    let field = runtime
        .get_mut(at)
        .filter(|f| f.len() > information.len())
        .ok_or("appimage: the update information does not fit its section")?;
    field.fill(0);
    for (to, from) in field.iter_mut().zip(information.bytes()) {
        *to = from;
    }
    Ok(())
}

/// Where the section `name` of a 64-bit ELF file is.
fn section(b: &[u8], name: &str) -> Option<std::ops::Range<usize>> {
    let u16_at = |at: usize| super::glibc::u16_at(b, at).map(usize::from);
    let (first, size, count) = (place(b, 0x28)?, u16_at(0x3a)?, u16_at(0x3c)?);
    let header = |i: usize| first.checked_add(i.checked_mul(size)?);
    let names = place(b, header(u16_at(0x3e)?)?.checked_add(0x18)?)?;
    (0..count).filter_map(header).find_map(|h| {
        let at = names.checked_add(usize::try_from(u32_at(b, h)?).ok()?)?;
        let said = b.get(at..)?.split(|c| *c == 0).next()?;
        let start = place(b, h.checked_add(0x18)?)?;
        let end = start.checked_add(place(b, h.checked_add(0x20)?)?)?;
        (said == name.as_bytes()).then_some(start..end)
    })
}

/// The `.zsync` file of `data`, served beside it as `name`. A line for each fact, an empty one, then for each
/// block its rolling sum and its MD4; the last block is filled with zeros.
pub(super) fn zsync(name: &str, data: &[u8]) -> Vec<u8> {
    let whole: String = sha1::Sha1::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    // `2,4,16`: two blocks in a row must match, by all four bytes of the one sum and all 16 of the other
    let mut out = format!(
        "zsync: 0.6.2\nFilename: {name}\nBlocksize: {BLOCK}\nLength: {}\nHash-Lengths: 2,4,16\nURL: {name}\nSHA-1: {whole}\n\n",
        data.len()
    )
    .into_bytes();
    for part in data.chunks(BLOCK) {
        let mut block = part.to_vec();
        block.resize(BLOCK, 0);
        out.extend_from_slice(&rolling(&block));
        out.extend_from_slice(&Md4::digest(&block));
    }
    out
}

/// The sum that is moved along a file one byte at a time: that of the bytes, and that of the bytes each
/// counted as often as there are bytes from it to the end, both on 16 bits.
fn rolling(block: &[u8]) -> [u8; 4] {
    let (mut a, mut b) = (0u16, 0u16);
    for byte in block {
        a = a.wrapping_add(u16::from(*byte));
        b = b.wrapping_add(a);
    }
    let ([a1, a2], [b1, b2]) = (a.to_be_bytes(), b.to_be_bytes());
    [a1, a2, b1, b2]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program with one section of 64 bytes named as the runtime's.
    fn elf() -> Vec<u8> {
        let mut b = vec![0u8; 0x40];
        b[..4].copy_from_slice(b"\x7fELF");
        let text = b.len();
        b.extend_from_slice(b"\0.names\0.upd_info\0");
        let field = b.len();
        b.resize(field + 64, 7);
        let headers = b.len();
        for (name, at, size) in [(0u32, 0, 0), (1, text, 18), (8, field, 64)] {
            let mut h = vec![0u8; 0x40];
            h[..4].copy_from_slice(&name.to_le_bytes());
            h[0x18..0x20].copy_from_slice(&(at as u64).to_le_bytes());
            h[0x20..0x28].copy_from_slice(&(size as u64).to_le_bytes());
            b.extend(h);
        }
        b[0x28..0x30].copy_from_slice(&(headers as u64).to_le_bytes());
        for (at, n) in [(0x3a, 0x40u16), (0x3c, 3), (0x3e, 1)] {
            b[at..at + 2].copy_from_slice(&n.to_le_bytes());
        }
        b
    }

    #[test]
    fn the_runtime_says_where_the_next_version_is() {
        let mut runtime = elf();
        let (before, said) = (runtime.len(), "gh-releases-zsync|a|b|latest|c-*.zsync");
        inform(&mut runtime, said).unwrap();
        let field = &runtime[section(&runtime, ".upd_info").unwrap()];
        assert_eq!((runtime.len(), field.len()), (before, 64));
        assert!(field.starts_with(said.as_bytes()) && field[said.len()..].iter().all(|b| *b == 0));
        // too long, or nowhere to write it: an error, never a cut address
        assert!(inform(&mut runtime, &"x".repeat(64)).is_err());
        assert!(inform(&mut b"\x7fELF".to_vec(), said).is_err());
        for n in 0..runtime.len() {
            let _ = inform(&mut runtime[..n].to_vec(), said);
        }
        // the name asked for is that of a release's own file, whatever its version
        let all = information().unwrap();
        let (start, end) = all.rsplit('|').next().unwrap().split_once('*').unwrap();
        let file = format!("{}.zsync", super::super::appimage::file_name("1.2.3"));
        assert!(file.starts_with(start) && file.ends_with(end), "{all} {file}");
    }

    #[test]
    fn the_sum_moves_along_a_file() {
        let data: Vec<u8> = (0..3 * BLOCK).map(|i| (i * 31 % 251) as u8).collect();
        let sums = |at: usize| {
            let [a1, a2, b1, b2] = rolling(&data[at..at + BLOCK]);
            (u16::from_be_bytes([a1, a2]), u16::from_be_bytes([b1, b2]))
        };
        // what a reader does for each byte: takes the first one out, the next one in
        let (mut a, mut b) = sums(0);
        for at in 0..BLOCK {
            let (out, new) = (u16::from(data[at]), u16::from(data[at + BLOCK]));
            a = a.wrapping_sub(out).wrapping_add(new);
            b = b.wrapping_sub(out.wrapping_mul(BLOCK as u16)).wrapping_add(a);
            assert_eq!((a, b), sums(at + 1));
        }
    }

    /// The file is read by the public `zsync` client where it is installed: an old file brought up to date.
    #[cfg(unix)]
    #[test]
    fn a_zsync_client_rebuilds_the_new_file_from_the_old() {
        use std::io::{Read as _, Write as _};
        if std::process::Command::new("zsync").arg("-V").output().is_err() {
            eprintln!("zsync is not installed: the file is not read by it");
            return;
        }
        let dir = crate::tempdir::TempDir::new("xtask-zsync");
        let mut x = 1u32;
        let mut new: Vec<u8> = (0..60 * BLOCK + 100)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect();
        // the old one: the same but for a hundred bytes, and pushed along by a few
        let mut old = b"before".to_vec();
        old.extend_from_slice(&new);
        new[30 * BLOCK..30 * BLOCK + 100].fill(9);
        std::fs::write(dir.join("old"), &old).unwrap();
        std::fs::write(dir.join("new.zsync"), zsync("new", &new)).unwrap();
        // a server of the new file, by parts as the client asks
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        let (served, sent) = (
            new.clone(),
            std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        );
        let count = std::sync::Arc::clone(&sent);
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let Ok(mut stream) = stream else { return };
                let (mut asked, mut one) = (Vec::new(), [0u8]);
                while stream.read(&mut one).is_ok_and(|n| n == 1) {
                    asked.push(one[0]);
                    if !asked.ends_with(b"\r\n\r\n") {
                        continue;
                    }
                    let text = String::from_utf8_lossy(&asked).to_lowercase();
                    let range = text
                        .split("bytes=")
                        .nth(1)
                        .unwrap()
                        .split(['\r', ','])
                        .next()
                        .unwrap();
                    let (from, to) = range.trim().split_once('-').unwrap();
                    let (from, to): (usize, usize) = (from.parse().unwrap(), to.parse().unwrap());
                    let part = &served[from..(to + 1).min(served.len())];
                    count.fetch_add(part.len(), std::sync::atomic::Ordering::Relaxed);
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{}\r\nContent-Length: {}\r\n\r\n",
                        from + part.len() - 1,
                        served.len(),
                        part.len()
                    );
                    stream.write_all(head.as_bytes()).unwrap();
                    stream.write_all(part).unwrap();
                    asked.clear();
                }
            }
        });
        let o = std::process::Command::new("zsync")
            .args([
                "-i",
                "old",
                "-o",
                "out",
                "-u",
                &format!("http://{address}/"),
                "new.zsync",
            ])
            .current_dir(&dir)
            .env("no_proxy", "127.0.0.1")
            .env_remove("http_proxy")
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        assert!(std::fs::read(dir.join("out")).unwrap() == new);
        let sent = sent.load(std::sync::atomic::Ordering::Relaxed);
        assert!(
            sent > 0 && sent < new.len() / 4,
            "{sent} bytes sent of {}",
            new.len()
        );
    }
}
