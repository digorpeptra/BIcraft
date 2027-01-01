//! The Linux AppImage of `cargo xtask dist`: the Linux archive's programs and desktop files as an
//! AppDir, packed as a SquashFS image behind AppImage's type 2 runtime.
//!
//! Role: create container (cli)
//!
//! The AppDir holds `AppRun` (packaging/linux/AppRun: the desktop app, or the CLI when called as
//! `bicraft-cli` or with `cli` first), the menu entry and the 256 px icon at its top (also as
//! `.DirIcon`), the archive's `bin/` and `share/` under `usr/`, the X11 and Wayland client
//! libraries a minimal machine may lack with the app's second place under `usr/lib/bicraft/`
//! ([`libs`]), and the licences of those and of the runtime. The graphics drivers, libX11, libxcb and glibc stay the system's. The image is gzip-compressed (zlib, which the runtime reads) with fixed
//! times, owners and entry order, so the same files give the same bytes. The runtime is the
//! pinned release below, downloaded once by `curl` into the target folder and checked against
//! its SHA-256; BIcraft itself never downloads it.

use std::io::{Cursor, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;

use backhand::compression::{CompressionAction, Compressor};
use backhand::kind::Kind;
use backhand::{BackhandError, FilesystemCompressor, FilesystemWriter, NodeHeader, SuperBlock};

use super::archive::Entry;
use super::{APP_ID, libs, sha256, updates};

/// The AppImage type 2 runtime release (github.com/AppImage/type2-runtime, MIT, tag `20251108`,
/// commit dd6cebedcbddde9c82f89b011e8e1d40b6e43868), its x86_64 file and that file's SHA-256.
pub(crate) const RUNTIME_VERSION: &str = "20251108";
pub(crate) const RUNTIME_URL: &str =
    "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64";
pub(crate) const RUNTIME_SHA256: &str = "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d";

/// The runtime's licence and where it comes from, shipped in the AppImage (licenses/appimage-runtime/).
const RUNTIME_LICENSE: [(&str, &[u8]); 2] = [
    (
        "LICENSE",
        include_bytes!("../../../licenses/appimage-runtime/LICENSE"),
    ),
    (
        "SOURCE.txt",
        include_bytes!("../../../licenses/appimage-runtime/SOURCE.txt"),
    ),
];

/// Times of every node of the image: 1980-01-01T00:00:00Z, the archives' time.
const MTIME: u32 = 315_532_800;

/// The archive files the AppImage leaves out: the install script copies an extracted archive.
const NOT_IN_APPDIR: [&str; 1] = ["install.sh"];

/// The AppDir of the Linux archive's `entries` (paths without the archive's top folder) and the
/// bundled `libraries` (paths in the AppDir, [`libs::entries`]).
pub fn appdir(entries: &[Entry], libraries: Vec<Entry>) -> Result<Vec<Entry>, String> {
    let find = |path: &str| {
        entries
            .iter()
            .find(|e| e.path == path)
            .map(|e| e.data.clone())
            .ok_or_else(|| format!("appimage: the archive has no {path}"))
    };
    let icon = find(&format!("share/icons/hicolor/256x256/apps/{APP_ID}.png"))?;
    let mut out = vec![
        Entry {
            path: "AppRun".into(),
            data: include_bytes!("../../../packaging/linux/AppRun").to_vec(),
            exec: true,
        },
        Entry {
            path: format!("{APP_ID}.desktop"),
            data: find(&format!("share/applications/{APP_ID}.desktop"))?,
            exec: false,
        },
        Entry {
            path: format!("{APP_ID}.png"),
            data: icon.clone(),
            exec: false,
        },
        Entry {
            path: ".DirIcon".into(),
            data: icon,
            exec: false,
        },
    ];
    for e in entries {
        if !NOT_IN_APPDIR.contains(&e.path.as_str()) {
            out.push(Entry {
                path: format!("usr/{}", e.path),
                data: e.data.clone(),
                exec: e.exec,
            });
        }
    }
    // the runtime's licence, which names the libraries linked into it
    for (name, data) in RUNTIME_LICENSE {
        out.push(Entry {
            path: format!("usr/share/doc/bicraft/licenses/appimage-runtime/{name}"),
            data: data.to_vec(),
            exec: false,
        });
    }
    // the app again, where it finds the bundled libraries
    out.push(Entry {
        path: libs::APP.into(),
        data: find("bin/bicraft")?,
        exec: true,
    });
    out.extend(libraries);
    Ok(out)
}

/// The image's compressor: zlib streams at level 9 with a 32 KiB window (squashfs-tools' gzip
/// defaults), made by the workspace's flate2 and its Rust backend, the one every other crate
/// writes with. backhand's own gzip would bring flate2's zlib-rs backend into the build.
struct Zlib;

impl CompressionAction for Zlib {
    type Error = BackhandError;
    type Compressor = Compressor;
    type FilesystemCompressor = FilesystemCompressor;
    type SuperBlock = SuperBlock;

    fn decompress(
        &self,
        bytes: &[u8],
        out: &mut Vec<u8>,
        compressor: Compressor,
    ) -> Result<(), BackhandError> {
        if compressor != Compressor::Gzip {
            return Err(BackhandError::UnsupportedCompression(format!("{compressor:?}")));
        }
        flate2::read::ZlibDecoder::new(bytes).read_to_end(out)?;
        Ok(())
    }

    fn compress(&self, bytes: &[u8], _: FilesystemCompressor, _: u32) -> Result<Vec<u8>, BackhandError> {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(bytes)?;
        Ok(z.finish()?)
    }
}

static ZLIB: Zlib = Zlib;

/// SquashFS 4.0, little-endian, compressed by [`Zlib`].
fn kind() -> Kind {
    Kind::new_v4(&ZLIB)
}

/// The SquashFS image of `entries`: folders 755, files 644 or 755, owned by root, all at
/// [`MTIME`] but the root folder (at 0: the writer sets no time on it); the writer keeps
/// each folder's entries sorted by name, whatever their order in `entries`.
pub fn squashfs(entries: &[Entry]) -> Result<Vec<u8>, String> {
    let err = |e: backhand::BackhandError| format!("appimage: squashfs: {e}");
    let node = |permissions| NodeHeader::new(permissions, 0, 0, MTIME);
    let mut fs = FilesystemWriter::default();
    fs.set_kind(kind());
    fs.set_time(MTIME);
    fs.set_only_root_id();
    fs.set_root_mode(0o755);
    fs.set_root_uid(0);
    fs.set_root_gid(0);
    fs.set_compressor(FilesystemCompressor::new(Compressor::Gzip, None).map_err(err)?);
    // each path's folders, shallow first, so a parent is pushed before its children
    let mut folders: Vec<&str> = Vec::new();
    for e in entries {
        let mut at = 0;
        while let Some(i) = e.path.get(at..).and_then(|rest| rest.find('/')) {
            let end = at + i;
            let dir = e.path.get(..end).unwrap_or_default();
            if !folders.contains(&dir) {
                folders.push(dir);
            }
            at = end + 1;
        }
    }
    for d in folders {
        fs.push_dir(d, node(0o755)).map_err(err)?;
    }
    for e in entries {
        let mode = if e.exec { 0o755 } else { 0o644 };
        fs.push_file(Cursor::new(e.data.as_slice()), &e.path, node(mode))
            .map_err(err)?;
    }
    let mut out = Cursor::new(Vec::new());
    let (_, size) = fs.write(&mut out).map_err(err)?;
    // the writer goes back over a duplicate file's data (the app's second entry): what follows
    // may be shorter, so its end is cut here
    let mut out = out.into_inner();
    out.truncate(usize::try_from(size).map_err(|e| format!("appimage: squashfs: {e}"))?);
    Ok(out)
}

/// The AppImage: `runtime` followed by the image of `appdir` (the runtime finds the image at
/// its own end).
pub fn assemble(runtime: &[u8], appdir: &[Entry]) -> Result<Vec<u8>, String> {
    check_runtime(runtime)?;
    let image = squashfs(appdir)?;
    let mut out = Vec::with_capacity(runtime.len().saturating_add(image.len()));
    out.extend_from_slice(runtime);
    out.extend_from_slice(&image);
    Ok(out)
}

/// An x86_64 ELF executable with AppImage's type 2 mark (`AI` 2 at offset 8).
fn check_runtime(runtime: &[u8]) -> Result<(), String> {
    if runtime.get(..4) != Some(&b"\x7fELF"[..]) || runtime.get(8..11) != Some(&b"AI\x02"[..]) {
        return Err("appimage: the runtime is not an AppImage type 2 runtime".into());
    }
    Ok(())
}

/// The pinned runtime: from `cache` when there, else downloaded there with `curl`; refused
/// unless its SHA-256 is [`RUNTIME_SHA256`].
pub fn runtime(cache: &Path) -> Result<Vec<u8>, String> {
    let data = fetch(
        cache,
        &format!("runtime-x86_64-{RUNTIME_VERSION}"),
        &[RUNTIME_URL.to_owned()],
        RUNTIME_SHA256,
    )?;
    check_runtime(&data)?;
    Ok(data)
}

/// The file `name` of `cache`, else downloaded there with `curl` from the first of `urls` that
/// answers; refused, and removed, unless its SHA-256 is `expected`.
pub(super) fn fetch(cache: &Path, name: &str, urls: &[String], expected: &str) -> Result<Vec<u8>, String> {
    let file = cache.join(name);
    if !file.is_file() {
        std::fs::create_dir_all(cache).map_err(|e| format!("appimage: {}: {e}", cache.display()))?;
        let part = cache.join(format!("{name}.part"));
        let mut done = Err(format!("appimage: {name}: no address"));
        for url in urls {
            eprintln!("dist: downloading {name} from {url}");
            let mut c = Command::new("curl");
            c.args([
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "--retry",
                "3",
                "--output",
            ])
            .arg(&part)
            .arg(url);
            done = crate::run(c, &format!("curl ({name})"));
            if done.is_ok() {
                break;
            }
        }
        done?;
        std::fs::rename(&part, &file).map_err(|e| format!("appimage: {}: {e}", file.display()))?;
    }
    let data = std::fs::read(&file).map_err(|e| format!("appimage: {}: {e}", file.display()))?;
    let hash = sha256::hex(&data);
    if hash != expected {
        let _ = std::fs::remove_file(&file);
        return Err(format!(
            "appimage: {} has SHA-256 {hash}, expected {expected}; removed",
            file.display()
        ));
    }
    Ok(data)
}

/// Writes `bicraft-<version>-x86_64.AppImage` into `out` from the Linux archive's `entries`, with
/// the runtime and the libraries' packages cached under `cache`; returns its path. With `updates`, it says
/// where its next version is, and the file that describes this one is written beside it ([`updates`]).
pub fn write(
    entries: &[Entry],
    version: &str,
    out: &Path,
    cache: &Path,
    updates: bool,
) -> Result<PathBuf, String> {
    let mut runtime = runtime(cache)?;
    if updates {
        updates::inform(&mut runtime, &updates::information()?)?;
    }
    let bytes = assemble(&runtime, &appdir(entries, libs::entries(cache)?)?)?;
    let name = file_name(version);
    // one of an earlier run would describe another file
    let beside = out.join(format!("{name}.zsync"));
    let described = if updates {
        std::fs::write(&beside, updates::zsync(&name, &bytes))
    } else if beside.exists() {
        std::fs::remove_file(&beside)
    } else {
        Ok(())
    };
    described.map_err(|e| format!("dist: {}: {e}", beside.display()))?;
    let path = out.join(&name);
    let tmp = out.join(format!("{name}.part"));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("dist: {}: {e}", tmp.display()))?;
    set_executable(&tmp)?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("dist: {}: {e}", path.display()))?;
    eprintln!("dist: wrote {} ({} bytes)", path.display(), bytes.len());
    Ok(path)
}

/// The AppImage's file name.
pub fn file_name(version: &str) -> String {
    format!("bicraft-{version}-x86_64.AppImage")
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("dist: {}: {e}", path.display()))
}

#[cfg(not(unix))]
fn set_executable(_: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, data: &[u8], exec: bool) -> Entry {
        Entry {
            path: path.into(),
            data: data.to_vec(),
            exec,
        }
    }

    /// The Linux archive's layout, small.
    fn archive() -> Vec<Entry> {
        vec![
            file("bin/bicraft", b"app", true),
            file("bin/bicraft-cli", b"cli", true),
            file("install.sh", b"#!/bin/sh\n", true),
            file(
                &format!("share/applications/{APP_ID}.desktop"),
                b"[Desktop Entry]\n",
                false,
            ),
            file(
                &format!("share/icons/hicolor/256x256/apps/{APP_ID}.png"),
                b"\x89PNG",
                false,
            ),
            file(
                &format!("share/metainfo/{APP_ID}.metainfo.xml"),
                b"<component/>",
                false,
            ),
            file("share/doc/bicraft/LICENSE-MIT", b"MIT", false),
        ]
    }

    #[test]
    fn appdir_has_apprun_entry_icon_and_the_archive_under_usr() {
        let lib = format!("{}/libA.so.1", libs::DIR);
        let dir = appdir(&archive(), vec![file(&lib, b"\x7fELF", false)]).unwrap();
        let get = |p: &str| dir.iter().find(|e| e.path == p);
        let run = get("AppRun").unwrap();
        assert!(run.exec && run.data.starts_with(b"#!/bin/sh\n"));
        assert_eq!(
            get(&format!("{APP_ID}.desktop")).unwrap().data,
            b"[Desktop Entry]\n"
        );
        assert_eq!(get(&format!("{APP_ID}.png")).unwrap().data, b"\x89PNG");
        assert_eq!(get(".DirIcon").unwrap().data, b"\x89PNG");
        assert!(get("usr/bin/bicraft").unwrap().exec && get("usr/bin/bicraft-cli").unwrap().exec);
        assert!(get(&format!("usr/share/metainfo/{APP_ID}.metainfo.xml")).is_some());
        assert!(get("usr/share/doc/bicraft/LICENSE-MIT").is_some());
        let rt = get("usr/share/doc/bicraft/licenses/appimage-runtime/LICENSE").unwrap();
        assert!(String::from_utf8_lossy(&rt.data).contains("MIT License"));
        assert_eq!(get(&lib).unwrap().data, b"\x7fELF");
        assert!(get(libs::APP).unwrap().exec && get(libs::APP).unwrap().data == b"app");
        // the install script is for the extracted archive; nothing is left at the top but these
        assert!(dir.iter().all(|e| !e.path.ends_with("install.sh")));
        assert!(
            dir.iter()
                .filter(|e| !e.path.contains('/'))
                .all(|e| ["AppRun", ".DirIcon"].contains(&e.path.as_str()) || e.path.starts_with(APP_ID))
        );
        // without the icon or the menu entry there is no AppDir
        let mut no_icon = archive();
        no_icon.retain(|e| !e.path.ends_with(".png"));
        assert!(appdir(&no_icon, Vec::new()).is_err());
    }

    #[test]
    fn squashfs_reads_back_with_modes_and_is_the_same_bytes_twice() {
        let dir = appdir(&archive(), Vec::new()).unwrap();
        let image = squashfs(&dir).unwrap();
        assert_eq!(image, squashfs(&dir).unwrap());
        // the entry order given does not change the image
        let mut reversed = appdir(&archive(), Vec::new()).unwrap();
        reversed.reverse();
        assert_eq!(image, squashfs(&reversed).unwrap());

        let fs = backhand::FilesystemReader::from_reader_with_offset_and_kind(Cursor::new(&image), 0, kind())
            .unwrap();
        let mut seen = Vec::new();
        for node in fs.files() {
            let path = node.fullpath.to_string_lossy().replace('\\', "/");
            // the writer keeps the root folder at time 0 (it has no setter for it): still fixed
            let mtime = if path == "/" { 0 } else { MTIME };
            assert_eq!(
                (node.header.uid, node.header.gid, node.header.mtime),
                (0, 0, mtime),
                "{path}"
            );
            if let backhand::InnerNode::File(f) = &node.inner {
                let mut data = Vec::new();
                std::io::Read::read_to_end(&mut fs.file(f).reader(), &mut data).unwrap();
                let want = dir.iter().find(|e| format!("/{}", e.path) == path).unwrap();
                assert_eq!(data, want.data, "{path}");
                assert_eq!(
                    node.header.permissions,
                    if want.exec { 0o755 } else { 0o644 },
                    "{path}"
                );
            } else {
                assert_eq!(node.header.permissions, 0o755, "{path}");
            }
            seen.push(path);
        }
        for p in ["/AppRun", "/usr/bin/bicraft-cli", "/usr/share/metainfo"] {
            assert!(seen.iter().any(|s| s == p), "{p} in {seen:?}");
        }
    }

    /// The app sits at two places of the AppDir: its bytes are in the image once.
    #[test]
    fn squashfs_stores_equal_files_once() {
        // bytes that do not compress (a linear congruential sequence)
        let mut x = 1u32;
        let app: Vec<u8> = (0..600_000)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect();
        let once = squashfs(&[file("a/bicraft", &app, true)]).unwrap().len();
        let twice = squashfs(&[file("a/bicraft", &app, true), file("b/bicraft", &app, true)])
            .unwrap()
            .len();
        assert!(once > app.len() / 2, "{once}");
        assert!(twice < once + app.len() / 10, "{once} then {twice}");
    }

    #[test]
    fn assemble_puts_the_image_after_the_runtime_and_refuses_other_files() {
        let mut runtime = b"\x7fELF\x02\x01\x01\0AI\x02".to_vec();
        runtime.resize(64, 0);
        let dir = appdir(&archive(), Vec::new()).unwrap();
        let app = assemble(&runtime, &dir).unwrap();
        assert!(app.starts_with(&runtime));
        assert_eq!(app.get(runtime.len()..), Some(squashfs(&dir).unwrap().as_slice()));
        assert_eq!(app.get(runtime.len()..runtime.len() + 4), Some(&b"hsqs"[..]));
        assert!(assemble(b"\x7fELF\x02\x01\x01\0\0\0\0", &dir).is_err());
        assert!(assemble(b"", &dir).is_err());
        assert_eq!(file_name("1.2.3"), "bicraft-1.2.3-x86_64.AppImage");
    }

    /// AppRun runs the desktop app, or the CLI when called as `bicraft-cli` or with `cli` first. On
    /// Linux alone: an AppImage runs nowhere else, and AppRun stops where glibc's loader for x86-64
    /// (`/lib64/ld-linux-x86-64.so.2`) is not there, as on a Mac.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn apprun_picks_the_program() {
        use std::os::unix::fs::PermissionsExt;
        let root = crate::tempdir::TempDir::new("xtask-apprun");
        let bin = root.join("usr/bin");
        std::fs::create_dir_all(&bin).unwrap();
        for name in ["bicraft", "bicraft-cli"] {
            let p = bin.join(name);
            std::fs::write(&p, format!("#!/bin/sh\necho {name} \"$@\"\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let apprun = root.join("AppRun");
        std::fs::write(&apprun, include_bytes!("../../../packaging/linux/AppRun")).unwrap();
        let run = |argv0: Option<&str>, args: &[&str]| {
            let mut c = Command::new("sh");
            c.arg(&apprun).args(args).env("APPDIR", &root).env_remove("ARGV0");
            if let Some(a) = argv0 {
                c.env("ARGV0", a);
            }
            let o = c.output().unwrap();
            assert!(o.status.success());
            String::from_utf8(o.stdout).unwrap().trim().to_owned()
        };
        let app = "/home/u/Apps/bicraft-1.2.3-x86_64.AppImage";
        assert_eq!(run(Some(app), &["--version"]), "bicraft --version");
        assert_eq!(run(Some(app), &["Sales.pbix"]), "bicraft Sales.pbix");
        assert_eq!(run(Some(app), &["cli", "mcp"]), "bicraft-cli mcp");
        assert_eq!(
            run(Some("/usr/local/bin/bicraft-cli"), &["--version"]),
            "bicraft-cli --version"
        );
        assert_eq!(run(Some("bicraft-cli"), &["help"]), "bicraft-cli help");
        // `cli` only counts first; a name that merely contains bicraft-cli is the app
        assert_eq!(run(Some(app), &["x.pbix", "cli"]), "bicraft x.pbix cli");
        assert_eq!(run(Some("/opt/bicraft-cli-old/BIcraft.AppImage"), &[]), "bicraft");
        // without the runtime's variables: the script's own folder and name
        let o = Command::new("sh")
            .arg(&apprun)
            .arg("--version")
            .env_remove("APPDIR")
            .env_remove("ARGV0")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "bicraft --version");
    }
}
