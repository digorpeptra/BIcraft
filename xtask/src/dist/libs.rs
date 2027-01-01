//! The X11 and Wayland client libraries the Linux AppImage carries (gap G260), taken from pinned
//! Ubuntu 22.04 packages.
//!
//! Role: unpack zip (cli)
//!
//! The desktop app loads its window libraries by name at run time, and a minimal machine may lack
//! some of them (docs/dev/interface.md, "Linux and the AppImage", says which are bundled and why the others stay
//! the system's). The app uses the system's copies when they are all there, as newer ones suit the
//! system's own files better. When one is missing, `usr/bin/bicraft` starts [`APP`], the same
//! program where its search path ([`super::LINUX_RUSTFLAGS`]) finds the bundled set, [`DIR`]
//! (apps/bicraft-desktop/src/window_libs.rs). No `LD_LIBRARY_PATH`: the programs the app starts
//! (a browser, `xdg-open`) would inherit it. Ubuntu 22.04 is the release the binaries are
//! built on, so the libraries need no newer glibc than the app. A package is an `ar` archive
//! whose `data.tar.zst` holds the files: `ar` and `tar` are read here, zstd by `ruzstd`.

use std::io::Read as _;
use std::path::Path;

use super::appimage;
use super::archive::Entry;

/// Where the libraries sit in the AppDir: `../window-libs` seen from [`APP`].
pub(crate) const DIR: &str = "usr/lib/bicraft/window-libs";

/// The desktop app's second place in the AppDir (`BUNDLED_APP` of window_libs.rs). The image
/// stores the program's bytes once.
pub(crate) const APP: &str = "usr/lib/bicraft/bin/bicraft";

/// Where the packages come from: Ubuntu's archive as of a date (`pool` paths), else Launchpad,
/// which keeps every published file by its name. The SHA-256 decides either way.
const SNAPSHOT: &str = "https://snapshot.ubuntu.com/ubuntu/20260401T000000Z/pool/main";
const LAUNCHPAD: &str = "https://launchpad.net/ubuntu/+archive/primary/+files";

/// The folder of the libraries in every package.
const LIB_DIR: &str = "usr/lib/x86_64-linux-gnu";

/// The most a package may hold once decompressed.
const MAX_TAR: u64 = 64 << 20;

/// A library of the AppImage and the package it comes from.
pub(crate) struct Library {
    /// The name the app or another library asks the loader for.
    pub soname: &'static str,
    /// The file of that library in the package.
    file: &'static str,
    pub package: &'static str,
    pub version: &'static str,
    /// The package's folder under `pool/main/`.
    pool: &'static str,
    pub sha256: &'static str,
    /// Its licence file under `licenses/appimage-libraries/`.
    pub license: &'static str,
}

/// The bundled libraries. libxkbcommon, libxkbcommon-x11 and libxcb-xkb are one matching set.
pub(crate) const LIBRARIES: [Library; 9] = [
    Library {
        soname: "libxkbcommon.so.0",
        file: "libxkbcommon.so.0.0.0",
        package: "libxkbcommon0",
        version: "1.4.0-1",
        pool: "libx/libxkbcommon",
        sha256: "a0470edb237d52b71ad41f755c043164abed01423585ed5ea19525b3baaf84f7",
        license: "libxkbcommon.txt",
    },
    Library {
        soname: "libxkbcommon-x11.so.0",
        file: "libxkbcommon-x11.so.0.0.0",
        package: "libxkbcommon-x11-0",
        version: "1.4.0-1",
        pool: "libx/libxkbcommon",
        sha256: "e29c40fab6e0f055218aee4c7e60cd61ea82283229d7ac7ac02e226e92a5b0d5",
        license: "libxkbcommon.txt",
    },
    Library {
        soname: "libxcb-xkb.so.1",
        file: "libxcb-xkb.so.1.0.0",
        package: "libxcb-xkb1",
        version: "1.14-3ubuntu3",
        pool: "libx/libxcb",
        sha256: "4cf69af3ff6a60b63f9f6ea6e7d27471114c6bcbcf3f981f7b88f361029e5eb8",
        license: "libxcb-xkb1.txt",
    },
    Library {
        soname: "libXcursor.so.1",
        file: "libXcursor.so.1.0.2",
        package: "libxcursor1",
        version: "1:1.2.0-2build4",
        pool: "libx/libxcursor",
        sha256: "4ea5fa73bc989f5b8cbeecfdb650e142920859837279d0a64891cb80aff9dfc8",
        license: "libxcursor1.txt",
    },
    Library {
        soname: "libXrender.so.1",
        file: "libXrender.so.1.3.0",
        package: "libxrender1",
        version: "1:0.9.10-1build4",
        pool: "libx/libxrender",
        sha256: "a68f6db4320b5963dd499b83b6cc8c7b5cd39b05e84862d5945da9244e4c96d6",
        license: "libxrender1.txt",
    },
    Library {
        soname: "libXfixes.so.3",
        file: "libXfixes.so.3.1.0",
        package: "libxfixes3",
        version: "1:6.0.0-1",
        pool: "libx/libxfixes",
        sha256: "f627555440060edf19801d77d369c99547cf47123fe4e30c5bdb8b664f0b4467",
        license: "libxfixes3.txt",
    },
    Library {
        soname: "libXi.so.6",
        file: "libXi.so.6.1.0",
        package: "libxi6",
        version: "2:1.8-1build1",
        pool: "libx/libxi",
        sha256: "47662736cca4be456fd42a5f0a9d3bed8a5cfad4ee08b809a95dde6004daf275",
        license: "libxi6.txt",
    },
    Library {
        soname: "libXext.so.6",
        file: "libXext.so.6.4.0",
        package: "libxext6",
        version: "2:1.3.4-1build1",
        pool: "libx/libxext",
        sha256: "875ec849749511dff61c8cc5a775f6f93427b9c3f392fdcec6925f14428e89cd",
        license: "libxext6.txt",
    },
    Library {
        soname: "libwayland-egl.so.1",
        file: "libwayland-egl.so.1.20.0",
        package: "libwayland-egl1",
        version: "1.20.0-1",
        pool: "w/wayland",
        sha256: "dd193ed94f24928d7a80d7d7f9e758bda2b5c791d21a7d6e0e7bf3e3e5d23f76",
        license: "libwayland-egl1.txt",
    },
];

/// The licence files of the libraries, and where they come from.
const LICENSES: [(&str, &[u8]); 9] = [
    (
        "SOURCE.txt",
        include_bytes!("../../../licenses/appimage-libraries/SOURCE.txt"),
    ),
    (
        "libxkbcommon.txt",
        include_bytes!("../../../licenses/appimage-libraries/libxkbcommon.txt"),
    ),
    (
        "libxcb-xkb1.txt",
        include_bytes!("../../../licenses/appimage-libraries/libxcb-xkb1.txt"),
    ),
    (
        "libxcursor1.txt",
        include_bytes!("../../../licenses/appimage-libraries/libxcursor1.txt"),
    ),
    (
        "libxrender1.txt",
        include_bytes!("../../../licenses/appimage-libraries/libxrender1.txt"),
    ),
    (
        "libxfixes3.txt",
        include_bytes!("../../../licenses/appimage-libraries/libxfixes3.txt"),
    ),
    (
        "libxi6.txt",
        include_bytes!("../../../licenses/appimage-libraries/libxi6.txt"),
    ),
    (
        "libxext6.txt",
        include_bytes!("../../../licenses/appimage-libraries/libxext6.txt"),
    ),
    (
        "libwayland-egl1.txt",
        include_bytes!("../../../licenses/appimage-libraries/libwayland-egl1.txt"),
    ),
];

impl Library {
    /// The package's file name: its version without the epoch.
    fn deb(&self) -> String {
        let version = self.version.split_once(':').map_or(self.version, |(_, v)| v);
        format!("{}_{version}_amd64.deb", self.package)
    }

    /// The addresses of the package, in the order they are tried.
    pub fn urls(&self) -> [String; 2] {
        let deb = self.deb();
        [
            format!("{SNAPSHOT}/{}/{deb}", self.pool),
            format!("{LAUNCHPAD}/{deb}"),
        ]
    }
}

/// The AppDir's entries for the libraries: each under its soname in [`DIR`], then their licences.
/// The packages are kept in `cache`.
pub fn entries(cache: &Path) -> Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    for l in &LIBRARIES {
        let deb = appimage::fetch(cache, &l.deb(), &l.urls(), l.sha256)?;
        let data = deb_file(&deb, &format!("{LIB_DIR}/{}", l.file))
            .map_err(|e| format!("appimage: {}: {e}", l.deb()))?;
        if !data.starts_with(b"\x7fELF") {
            return Err(format!("appimage: {}: {} is not a library", l.deb(), l.file));
        }
        super::glibc::within(super::glibc::floor(&data)).map_err(|e| format!("{e} ({})", l.deb()))?;
        out.push(Entry {
            path: format!("{DIR}/{}", l.soname),
            data,
            exec: false,
        });
    }
    out.extend(licenses());
    Ok(out)
}

fn licenses() -> impl Iterator<Item = Entry> {
    LICENSES.into_iter().map(|(name, data)| Entry {
        path: format!("usr/share/doc/bicraft/licenses/appimage-libraries/{name}"),
        data: data.to_vec(),
        exec: false,
    })
}

/// The regular file `path` of the Debian package `deb`.
fn deb_file(deb: &[u8], path: &str) -> Result<Vec<u8>, String> {
    let zst = ar_member(deb, "data.tar.zst").ok_or("no data.tar.zst in the package")?;
    let mut tar = Vec::new();
    ruzstd::decoding::StreamingDecoder::new(zst)
        .map_err(|e| format!("data.tar.zst: {e}"))?
        .take(MAX_TAR)
        .read_to_end(&mut tar)
        .map_err(|e| format!("data.tar.zst: {e}"))?;
    tar_file(&tar, path)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| format!("no {path} in the package"))
}

/// The member `name` of an `ar` archive: 60-byte headers (name in 16 bytes, size in decimal at
/// 48), each member padded to an even length.
fn ar_member<'a>(ar: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let mut rest = ar.strip_prefix(b"!<arch>\n")?;
    loop {
        let field = |r: std::ops::Range<usize>| std::str::from_utf8(rest.get(r)?).ok();
        let member = field(0..16)?.trim_end().trim_end_matches('/');
        let size: usize = field(48..58)?.trim_end().parse().ok()?;
        let end = size.checked_add(60)?;
        if member == name {
            return rest.get(60..end);
        }
        rest = rest.get(end.checked_add(size % 2)?..)?;
    }
}

/// The regular file `path` of a tar archive (paths start with `./` in a package).
fn tar_file<'a>(tar: &'a [u8], path: &str) -> Option<&'a [u8]> {
    let mut rest = tar;
    loop {
        let field = |r: std::ops::Range<usize>| {
            let bytes = rest.get(r)?;
            std::str::from_utf8(bytes.split(|b| *b == 0).next()?).ok()
        };
        let name = field(0..100)?;
        let size = usize::from_str_radix(field(124..136)?.trim(), 8).ok()?;
        let end = size.checked_add(512)?;
        if name.strip_prefix("./").unwrap_or(name) == path && rest.get(156) == Some(&b'0') {
            return rest.get(512..end);
        }
        rest = rest.get(end.checked_next_multiple_of(512)?..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A package with `files`, as `dpkg-deb` lays it out: a control member of odd length first.
    fn deb(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar = Vec::new();
        for (path, data) in files {
            let header = super::super::archive::header(path, data.len() as u64, 0o644, b'0').unwrap();
            tar.extend_from_slice(&header);
            tar.extend_from_slice(data);
            tar.resize(tar.len().next_multiple_of(512), 0);
        }
        tar.resize(tar.len() + 1024, 0);
        let data =
            ruzstd::encoding::compress_to_vec(tar.as_slice(), ruzstd::encoding::CompressionLevel::Fastest);
        let mut ar = b"!<arch>\n".to_vec();
        for (name, body) in [
            ("debian-binary", &b"2.0\n"[..]),
            ("control.tar.zst", b"odd"),
            ("data.tar.zst", &data),
        ] {
            ar.extend_from_slice(
                format!(
                    "{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
                    0,
                    0,
                    0,
                    100644,
                    body.len()
                )
                .as_bytes(),
            );
            ar.extend_from_slice(body);
            if body.len() % 2 == 1 {
                ar.push(b'\n');
            }
        }
        ar
    }

    #[test]
    fn a_library_is_read_from_its_package() {
        let long = vec![7u8; 1500];
        let deb = deb(&[
            ("./usr/share/doc/a", &long),
            ("./usr/lib/libA.so.1.0", b"\x7fELF-a"),
        ]);
        assert_eq!(deb_file(&deb, "usr/lib/libA.so.1.0").unwrap(), b"\x7fELF-a");
        assert_eq!(deb_file(&deb, "usr/share/doc/a").unwrap(), long);
        assert!(deb_file(&deb, "usr/lib/libB.so").is_err());
        // a file cut anywhere is an error, not a panic
        for n in 0..deb.len() {
            assert!(
                deb_file(&deb[..n], "usr/lib/libB.so").is_err(),
                "cut at {n} bytes"
            );
        }
    }

    /// Every library comes with a licence text of the permissive family it is listed under.
    #[test]
    fn every_library_ships_its_licence() {
        for l in &LIBRARIES {
            let text = LICENSES
                .iter()
                .find(|(n, _)| *n == l.license)
                .map(|(_, t)| String::from_utf8_lossy(t))
                .unwrap_or_else(|| panic!("{}: no licence", l.soname));
            assert!(text.contains("without fee") || text.contains("free of charge"));
            assert!(!text.contains("GNU"), "{}", l.license);
            let source = String::from_utf8_lossy(LICENSES[0].1);
            assert!(
                source
                    .lines()
                    .any(|line| line.contains(l.soname) && line.contains(l.version)),
                "{} {} is not in SOURCE.txt",
                l.soname,
                l.version
            );
        }
    }
}
