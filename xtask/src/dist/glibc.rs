//! The glibc the Linux programs ask for: read from their version table, refused when newer than the
//! documented one, and lowered where only the name of a version is new (G536).
//!
//! Role: check function (cli)
//!
//! A program names, for each function it takes from the system, the version of the library that first had it
//! in that form. glibc 2.35 gave `hypot` and `hypotf` a new version because they no longer call the
//! program's own error handler (`matherr`, gone since glibc 2.27); the version before it is kept in every later
//! glibc and has the same arguments and result. Linked on Ubuntu 22.04 the programs take the new one, and a
//! system of glibc 2.34 (Red Hat Enterprise Linux 9) refuses to start them for it. [`lower`] writes the
//! version before it in the table. The layout is that of the ELF format's symbol versions (Linux Standard Base
//! Core 5.0, chapter 11.7).

use std::ops::Range;

/// The oldest glibc the Linux release runs on, as documented (docs/dev/interface.md, "What each distribution
/// needs").
pub(super) const GLIBC: (u32, u32) = (2, 34);

/// The functions whose version is lowered, all of `libm`: the version they have since, and the one before.
const RENAMED: [&str; 2] = ["hypot", "hypotf"];
const SINCE: &str = "GLIBC_2.35";
const BEFORE: &str = "GLIBC_2.2.5";
const LIBRARY: &str = "libm.so.6";

/// A version a program asks of a library: an entry of `.gnu.version_r`.
#[derive(Debug, PartialEq)]
struct Need {
    library: String,
    version: String,
    /// The number the symbols of that version have in `.gnu.version`.
    index: u16,
    /// Where the entry is in the file.
    at: usize,
}

/// The sections of a 64-bit little-endian ELF file that give its symbols' versions.
struct Tables {
    strings: Range<usize>,
    symbols: Range<usize>,
    versions: Range<usize>,
    needs: Range<usize>,
}

pub(super) fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    let end = at.checked_add(2)?;
    Some(u16::from_le_bytes(b.get(at..end)?.try_into().ok()?))
}
pub(super) fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    Some(u32::from_le_bytes(b.get(at..end)?.try_into().ok()?))
}
pub(super) fn place(b: &[u8], at: usize) -> Option<usize> {
    let end = at.checked_add(8)?;
    usize::try_from(u64::from_le_bytes(b.get(at..end)?.try_into().ok()?)).ok()
}

/// The sections, found by their types; `None` when one is missing or the file is not of that kind.
fn tables(b: &[u8]) -> Option<Tables> {
    const DYNSYM: u32 = 11;
    const VERNEED: u32 = 0x6fff_fffe;
    const VERSYM: u32 = 0x6fff_ffff;
    if b.get(..6)? != b"\x7fELF\x02\x01" {
        return None;
    }
    let (first, size, count) = (
        place(b, 0x28)?,
        usize::from(u16_at(b, 0x3a)?),
        usize::from(u16_at(b, 0x3c)?),
    );
    let header = |i: usize| first.checked_add(i.checked_mul(size)?);
    let range = |h: usize| {
        let start = place(b, h.checked_add(0x18)?)?;
        Some(start..start.checked_add(place(b, h.checked_add(0x20)?)?)?)
    };
    let of_type = |t: u32| {
        (0..count)
            .filter_map(header)
            .find(|h| u32_at(b, h + 4) == Some(t))
    };
    let symbols = of_type(DYNSYM)?;
    Some(Tables {
        strings: range(header(usize::try_from(u32_at(b, symbols + 0x28)?).ok()?)?)?,
        symbols: range(symbols)?,
        versions: range(of_type(VERSYM)?)?,
        needs: range(of_type(VERNEED)?)?,
    })
}

/// The text at `offset` of the strings.
fn text(b: &[u8], t: &Tables, offset: u32) -> Option<String> {
    let rest = b.get(t.strings.clone())?.get(usize::try_from(offset).ok()?..)?;
    let name = rest.split(|c| *c == 0).next()?;
    Some(String::from_utf8_lossy(name).into_owned())
}

/// Every version asked of every library. The entries are chained by their distances.
fn needs(b: &[u8], t: &Tables) -> Option<Vec<Need>> {
    let mut out = Vec::new();
    let mut file = t.needs.start;
    // (a chain that loops is cut by the size of the section: 16 bytes an entry)
    let most = t.needs.len() / 16;
    loop {
        let library = text(b, t, u32_at(b, file.checked_add(4)?)?)?;
        let mut at = file.checked_add(usize::try_from(u32_at(b, file.checked_add(8)?)?).ok()?)?;
        loop {
            out.push(Need {
                library: library.clone(),
                version: text(b, t, u32_at(b, at.checked_add(8)?)?)?,
                index: u16_at(b, at.checked_add(6)?)?,
                at,
            });
            match usize::try_from(u32_at(b, at.checked_add(12)?)?).ok()? {
                0 => break,
                _ if out.len() > most => return None,
                next => at = at.checked_add(next)?,
            }
        }
        match usize::try_from(u32_at(b, file.checked_add(12)?)?).ok()? {
            0 => return Some(out),
            next => file = file.checked_add(next)?,
        }
    }
}

/// The highest `GLIBC_x.y` a program asks for: the oldest glibc it runs on.
pub(super) fn floor(program: &[u8]) -> Option<(u32, u32)> {
    let t = tables(program)?;
    needs(program, &t)?
        .iter()
        .filter_map(|n| {
            let mut parts = n.version.strip_prefix("GLIBC_")?.split('.').map(str::parse);
            Some((parts.next()?.ok()?, parts.next()?.ok()?))
        })
        .max()
}

/// Err when programs whose [`floor`] is `floor` need a newer glibc than [`GLIBC`].
pub(super) fn within(floor: Option<(u32, u32)>) -> Result<(), String> {
    match floor {
        Some((maj, min)) if (maj, min) > GLIBC => Err(format!(
            "dist: the programs need glibc {maj}.{min}, newer than the documented {}.{}: build on Ubuntu \
             22.04 as the release does, or pass --any-glibc for an archive of your own (docs/dev/releasing.md)",
            GLIBC.0, GLIBC.1
        )),
        _ => Ok(()),
    }
}

/// Has `program` take the functions of [`RENAMED`] in the version before the new one; whether it did. Left
/// as it is when another function needs the new version: lowering the number alone would be a lie.
pub(super) fn lower(program: &mut [u8]) -> bool {
    let Some((entry, name)) = lowered(program) else {
        return false;
    };
    let hash = hash(BEFORE).to_le_bytes();
    for (at, bytes) in [(entry, hash), (entry + 8, name.to_le_bytes())] {
        if let Some(field) = program.get_mut(at..at + 4) {
            field.copy_from_slice(&bytes);
        }
    }
    true
}

/// The entry to rewrite, and where the older version's name is among the strings.
fn lowered(b: &[u8]) -> Option<(usize, u32)> {
    let t = tables(b)?;
    let need = needs(b, &t)?
        .into_iter()
        .find(|n| n.library == LIBRARY && n.version == SINCE)?;
    let count = t.versions.len() / 2;
    for i in 0..count {
        // the highest bit hides a symbol
        if u16_at(b, t.versions.start + i * 2)? & 0x7fff != need.index {
            continue;
        }
        let symbol = text(
            b,
            &t,
            u32_at(b, t.symbols.start.checked_add(i.checked_mul(24)?)?)?,
        )?;
        if !RENAMED.contains(&symbol.as_str()) {
            return None;
        }
    }
    // every program names it: the oldest version of the C library on this processor
    let wanted = format!("\0{BEFORE}\0");
    let strings = b.get(t.strings.clone())?;
    let at = strings
        .windows(wanted.len())
        .position(|w| w == wanted.as_bytes())?;
    Some((need.at, u32::try_from(at + 1).ok()?))
}

/// The hash the loader compares a version's name by (System V ABI, "Hash Table").
fn hash(name: &str) -> u32 {
    name.bytes().fold(0u32, |h, c| {
        let h = (h << 4).wrapping_add(u32::from(c));
        let high = h & 0xf000_0000;
        (h ^ (high >> 24)) & !high
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program of the system's compiler that calls `hypot` with what it is given, and `more`.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn program(dir: &std::path::Path, more: &str) -> Vec<u8> {
        let (source, out) = (dir.join("main.rs"), dir.join("program"));
        std::fs::write(
            &source,
            format!(
                "fn main() {{ let n = std::env::args().count() as f64; {more}
                 println!(\"{{}} {{}}\", (n * 3.0).hypot(n * 4.0), (n as f32 * 5.0).hypot(12.0)) }}"
            ),
        )
        .unwrap();
        let built = std::process::Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args(["--edition", "2024", "-o"])
            .arg(&out)
            .arg(&source)
            .status()
            .unwrap();
        assert!(built.success());
        std::fs::read(&out).unwrap()
    }

    /// The loader and the system's own library are the judges: the program lowered still starts and
    /// answers, and no longer asks for 2.35.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn hypot_is_taken_in_the_version_every_glibc_has() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = crate::tempdir::TempDir::new("xtask-glibc");
        let mut bytes = program(&dir, "");
        let asks = |b: &[u8]| {
            let t = tables(b).unwrap();
            needs(b, &t)
                .unwrap()
                .into_iter()
                .filter(|n| n.library == LIBRARY)
                .map(|n| n.version)
                .collect::<Vec<_>>()
        };
        if !asks(&bytes).iter().any(|v| v == SINCE) {
            eprintln!("this system's glibc is older than 2.35: nothing to lower");
            return;
        }
        assert!(floor(&bytes) >= Some((2, 35)));
        assert!(lower(&mut bytes));
        assert!(asks(&bytes).iter().all(|v| v == BEFORE), "{:?}", asks(&bytes));
        assert!(!lower(&mut bytes), "once is enough");
        let lowered = dir.join("lowered");
        std::fs::write(&lowered, &bytes).unwrap();
        std::fs::set_permissions(&lowered, std::fs::Permissions::from_mode(0o755)).unwrap();
        let o = std::process::Command::new(&lowered).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "5 13", "{o:?}");
    }

    /// A file cut anywhere, or with a number changed anywhere in its tables, is no panic.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn a_damaged_program_is_no_panic() {
        let dir = crate::tempdir::TempDir::new("xtask-glibc-cut");
        let bytes = program(&dir, "");
        let t = tables(&bytes).unwrap();
        for n in (0..bytes.len()).step_by(bytes.len() / 200) {
            let _ = (floor(&bytes[..n]), lower(&mut bytes[..n].to_vec()));
        }
        for at in (0..0x40).chain(t.needs) {
            let mut b = bytes.clone();
            b[at] = 0xff;
            let _ = (floor(&b), lower(&mut b));
        }
    }

    #[test]
    fn the_documented_glibc_is_the_one_the_check_goes_by() {
        let (maj, min) = GLIBC;
        assert!(within(None).is_ok() && within(Some((maj, min))).is_ok());
        // 2.4 is older than 2.34, whatever the order of the texts
        assert!(within(Some((maj, 4))).is_ok());
        let e = within(Some((maj, min + 1))).unwrap_err();
        assert!(e.contains(&format!("{maj}.{}", min + 1)), "{e}");
        for doc in ["docs/desktop.md", "docs/dev/releasing.md"] {
            let text = std::fs::read_to_string(crate::root().join(doc)).unwrap();
            assert!(text.contains(&format!("glibc {maj}.{min} or later")), "{doc}");
        }
    }
}
