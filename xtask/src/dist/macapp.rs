//! The macOS application of the archive, `BIcraft.app`: what Finder, the Dock and Launchpad show and start
//! (docs/dev/releasing.md, "The macOS application", G133).
//!
//! Role: create container (cli)
//!
//! A bundle is a folder of a fixed shape: `Contents/Info.plist` says what it is, `Contents/MacOS/` holds the
//! program, `Contents/Resources/` its icon. `bin/bicraft` of the archive is a link to that program, which is
//! stored once. No file type is declared: macOS gives a file double-clicked in Finder to the running program by
//! an event that winit does not pass on, so the app would open without the file.

use std::path::Path;
use std::process::Command;

use super::archive::Entry;
use super::{APP_ID, ICON_SVG, SMALL_ICON_SVG, icon_png};

/// The bundle's folder in the archive.
pub(super) const BUNDLE: &str = "BIcraft.app";
/// The app's program in the archive, and what `bin/bicraft` leads to.
pub(super) const PROGRAM: &str = "BIcraft.app/Contents/MacOS/bicraft";
pub(super) const LINK: (&str, &str) = ("bin/bicraft", "../BIcraft.app/Contents/MacOS/bicraft");

/// The oldest macOS the window starts on (docs/install.md).
const MACOS: &str = "11.0";

/// The pictures of an `.icns` file: their type and their size in pixels. The types of a doubled resolution
/// (`ic11` to `ic14`, `ic10`) hold the picture of twice the size they are shown at.
const ICONS: [(&[u8; 4], u32); 8] = [
    (b"icp4", 16),
    (b"ic11", 32),
    (b"ic12", 64),
    (b"ic07", 128),
    (b"ic13", 256),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic10", 1024),
];

/// The bundle around `program`, for `version`.
pub(super) fn entries(program: Vec<u8>, version: &str) -> Result<Vec<Entry>, String> {
    let file = |path: String, data: Vec<u8>, exec: bool| Entry { path, data, exec };
    Ok(vec![
        file(
            format!("{BUNDLE}/Contents/Info.plist"),
            plist(version).into_bytes(),
            false,
        ),
        file(PROGRAM.to_owned(), program, true),
        file(
            format!("{BUNDLE}/Contents/Resources/bicraft.icns"),
            icns()?,
            false,
        ),
    ])
}

/// What the bundle says of itself (Apple, "Information Property List").
fn plist(version: &str) -> String {
    // a version of numbers alone: `1.2.3-rc.1` is `1.2.3`
    let numbers = version.split(['-', '+']).next().unwrap_or(version);
    let texts = [
        ("CFBundleDevelopmentRegion", "en"),
        ("CFBundleDisplayName", "BIcraft"),
        ("CFBundleExecutable", "bicraft"),
        ("CFBundleIconFile", "bicraft"),
        ("CFBundleIdentifier", APP_ID),
        ("CFBundleInfoDictionaryVersion", "6.0"),
        ("CFBundleName", "BIcraft"),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", numbers),
        ("CFBundleVersion", numbers),
        ("LSApplicationCategoryType", "public.app-category.business"),
        ("LSMinimumSystemVersion", MACOS),
    ];
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n",
    );
    for (key, value) in texts {
        out.push_str(&format!("\t<key>{key}</key>\n\t<string>{value}</string>\n"));
    }
    // drawn at the screen's own resolution, and on the processor's graphics where there are two
    for key in ["NSHighResolutionCapable", "NSSupportsAutomaticGraphicsSwitching"] {
        out.push_str(&format!("\t<key>{key}</key>\n\t<true/>\n"));
    }
    out.push_str("</dict>\n</plist>\n");
    out
}

/// The app's icon at each size of [`ICONS`]: `icns`, the length of the whole, then each picture as PNG behind
/// its type and its length, in big-endian numbers that count their own eight bytes.
fn icns() -> Result<Vec<u8>, String> {
    let read = |svg: &str| std::fs::read(crate::root().join(svg)).map_err(|e| format!("dist: {svg}: {e}"));
    let (svg, small) = (read(ICON_SVG)?, read(SMALL_ICON_SVG)?);
    let length = |n: usize| {
        u32::try_from(n.saturating_add(8))
            .map(u32::to_be_bytes)
            .map_err(|_| "dist: the icon is too large".to_owned())
    };
    let mut pictures = Vec::new();
    for (kind, size) in ICONS {
        let png = icon_png(if size <= 24 { &small } else { &svg }, size)?;
        pictures.extend_from_slice(kind);
        pictures.extend_from_slice(&length(png.len())?);
        pictures.extend_from_slice(&png);
    }
    let mut out = b"icns".to_vec();
    out.extend_from_slice(&length(pictures.len())?);
    out.extend_from_slice(&pictures);
    Ok(out)
}

/// `bundle` closed by a signature that names nobody (`codesign --sign -`), made in `scratch`. The linker
/// already signs a program that way; without one over the whole bundle, macOS calls a downloaded application
/// damaged and does not offer to open it. On a Mac only, whose tool it is; where the tool fails, the
/// bundle is given back as it was and the archive is made all the same.
pub(super) fn closed(bundle: Vec<Entry>, scratch: &Path) -> Vec<Entry> {
    if !cfg!(target_os = "macos") {
        return bundle;
    }
    let signed = signed(&bundle, scratch);
    let _ = std::fs::remove_dir_all(scratch);
    signed.unwrap_or_else(|e| {
        eprintln!("dist: {BUNDLE} has no signature over the whole: {e}");
        bundle
    })
}

fn signed(bundle: &[Entry], scratch: &Path) -> Result<Vec<Entry>, String> {
    let said = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    for e in bundle {
        let to = scratch.join(&e.path);
        let folder = to.parent().unwrap_or(scratch);
        std::fs::create_dir_all(folder).map_err(|e| said(folder, e))?;
        std::fs::write(&to, &e.data).map_err(|e| said(&to, e))?;
        #[cfg(unix)]
        if e.exec {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755))
                .map_err(|e| said(&to, e))?;
        }
    }
    let app = scratch.join(BUNDLE);
    for args in [
        &["--force", "--sign", "-"][..],
        &["--verify", "--strict", "--deep"][..],
    ] {
        let mut c = Command::new("codesign");
        c.args(args).arg(&app);
        crate::run(c, &format!("codesign {}", args.join(" ")))?;
    }
    let mut out = bundle
        .iter()
        .map(|e| {
            let from = scratch.join(&e.path);
            Ok(Entry {
                path: e.path.clone(),
                data: std::fs::read(&from).map_err(|e| said(&from, e))?,
                exec: e.exec,
            })
        })
        .collect::<Result<Vec<Entry>, String>>()?;
    let seal = format!("{BUNDLE}/Contents/_CodeSignature/CodeResources");
    let from = scratch.join(&seal);
    out.push(Entry {
        data: std::fs::read(&from).map_err(|e| said(&from, e))?,
        path: seal,
        exec: false,
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_holds_a_picture_of_each_size() {
        let icon = icns().unwrap();
        let number = |at: usize| u32::from_be_bytes(icon[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!((&icon[..4], number(4)), (&b"icns"[..], icon.len()));
        let (mut at, mut seen) = (8, Vec::new());
        while at < icon.len() {
            let end = at + number(at + 4);
            let picture = tiny_skia::Pixmap::decode_png(&icon[at + 8..end]).unwrap();
            assert_eq!(picture.width(), picture.height());
            seen.push((icon[at..at + 4].to_vec(), picture.width()));
            at = end;
        }
        let wanted: Vec<_> = ICONS.iter().map(|(k, s)| (k.to_vec(), *s)).collect();
        assert_eq!(seen, wanted);
    }

    /// What the plist names is in the bundle, and the link of `bin/` leads to the program.
    #[test]
    fn the_bundle_holds_what_it_names() {
        let all = entries(b"program".to_vec(), "1.2.3-rc.1").unwrap();
        let text = String::from_utf8(all[0].data.clone()).unwrap();
        let value = |key: &str| {
            let rest = text
                .split_once(&format!("<key>{key}</key>\n\t<string>"))
                .unwrap()
                .1;
            rest.split_once('<').unwrap().0.to_owned()
        };
        let has = |path: String| all.iter().any(|e| e.path == path);
        assert!(has(format!(
            "{BUNDLE}/Contents/MacOS/{}",
            value("CFBundleExecutable")
        )));
        assert!(has(format!(
            "{BUNDLE}/Contents/Resources/{}.icns",
            value("CFBundleIconFile")
        )));
        assert_eq!(value("CFBundleShortVersionString"), "1.2.3");
        // the oldest macOS is the one the install page promises
        let page = std::fs::read_to_string(crate::root().join("docs/install.md")).unwrap();
        let oldest = value("LSMinimumSystemVersion");
        assert!(page.contains(&format!("needs macOS {} or later", oldest.trim_end_matches(".0"))));
        assert_eq!(LINK.1.strip_prefix("../"), Some(PROGRAM));
        assert!(is_xml(&text), "{text}");
    }

    /// Every mark opened is closed, in order.
    fn is_xml(text: &str) -> bool {
        resvg::usvg::roxmltree::Document::parse_with_options(
            text,
            resvg::usvg::roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .is_ok()
    }

    /// The install script, run as a user runs it: the application beside the others, `bin/bicraft` leading to
    /// it, and a second run over the first, or over the program alone of an older version.
    #[cfg(unix)]
    #[test]
    fn the_install_script_puts_the_application_in_its_place() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = crate::tempdir::TempDir::new("xtask macos install");
        let from = dir.join("archive");
        let program = |version: &str| format!("#!/bin/sh\necho \"{version}\"\n").into_bytes();
        let unpack = |version: &str| {
            let _ = std::fs::remove_dir_all(&from);
            let mut all = entries(program(&format!("bicraft {version}")), version).unwrap();
            let other = |path: &str, data: Vec<u8>, exec| Entry {
                path: path.into(),
                data,
                exec,
            };
            all.push(other(
                "bin/bicraft-cli",
                program(&format!("bicraft-cli {version}")),
                true,
            ));
            all.push(other("share/doc/bicraft/README.md", b"read".to_vec(), false));
            all.push(other(
                "install.sh",
                include_bytes!("../../../packaging/macos/install.sh").to_vec(),
                true,
            ));
            // packed and unpacked as a user has it: the link is one
            let bytes = super::super::archive::tar_gz("archive", &all, &[LINK]).unwrap();
            let file = dir.join("a.tar.gz");
            std::fs::write(&file, bytes).unwrap();
            let done = Command::new("tar")
                .arg("-xzf")
                .arg(&file)
                .arg("-C")
                .arg(&*dir)
                .status()
                .unwrap();
            assert!(done.success());
            assert!(from.join("bin/bicraft").is_symlink());
        };
        let home = dir.join("home");
        let install = |args: &[&Path]| {
            let o = Command::new("sh")
                .arg(from.join("install.sh"))
                .args(args)
                .env("HOME", &home)
                .output()
                .unwrap();
            assert!(o.status.success(), "{o:?}");
            String::from_utf8(o.stdout).unwrap()
        };
        let runs = |p: &Path| {
            let o = Command::new(p).output().unwrap();
            String::from_utf8(o.stdout).unwrap().trim().to_owned()
        };
        // an older version: a program, no application
        let bin = home.join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("bicraft"), program("old")).unwrap();
        std::fs::set_permissions(bin.join("bicraft"), std::fs::Permissions::from_mode(0o755)).unwrap();
        for version in ["1.0.0", "1.0.1"] {
            unpack(version);
            let said = install(&[]);
            let app = home.join("Applications").join(BUNDLE);
            assert!(said.contains(&app.display().to_string()), "{said}");
            assert_eq!(
                runs(&app.join("Contents/MacOS/bicraft")),
                format!("bicraft {version}")
            );
            assert_eq!(runs(&bin.join("bicraft")), format!("bicraft {version}"));
            let plist = std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap();
            assert!(plist.contains(version));
        }
        // nothing left of the replacement
        let left = std::fs::read_dir(home.join("Applications")).unwrap().count();
        assert_eq!(left, 1);
        // a prefix holds all of it: the user's own folders are not touched
        let prefix = dir.join("a prefix");
        install(&[&prefix]);
        assert!(prefix.join("Applications").join(BUNDLE).is_dir());
        assert_eq!(runs(&prefix.join("bin/bicraft")), "bicraft 1.0.1");
    }
}
