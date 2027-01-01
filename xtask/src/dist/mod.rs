//! `cargo xtask dist`: release archives of BIcraft's two binaries, the desktop app `bicraft` and
//! the CLI `bicraft-cli`, built and packaged locally.
//!
//! On Windows it builds `x86_64-pc-windows-msvc` itself and the Linux archive inside WSL (the
//! `xtask wsl` mechanism runs `cargo xtask dist --only linux` there). On Linux it builds the Linux
//! archive only, on macOS the macOS archive of the Mac's own architecture (Apple's SDK builds
//! macOS binaries on a Mac only: release.yml runs it on GitHub's macOS runners). Nothing is
//! uploaded. See docs/dev/releasing.md.

pub(crate) mod appimage;
mod archive;
pub(crate) mod libs;
pub mod notices;
mod sha256;
mod smoke;
mod visuals;

use std::path::{Path, PathBuf};
use std::process::Command;

use archive::Entry;

const USAGE: &str = "\
usage: cargo xtask dist [--out DIR] [--only windows|linux|macos] [--no-build] [--no-smoke] [--any-glibc] [--webui DIR]

  --out DIR      output folder (default: $BICRAFT_DIST_DIR, else ~/bicraft-dist)
  --only T       build and package one target (default: windows and linux on Windows, the
                 host's own elsewhere; macos is the Mac's own architecture, arm64 or x64)
  --no-build     package the release binaries already built
  --no-smoke     skip the checks run from the extracted archives
  --any-glibc    Linux: accept programs that need a newer glibc than the documented one (a build
                 for this machine on a recent distribution; the archive's README says which)
  --webui DIR    the browser app bundle to embed (default: built by `cargo xtask webui`;
                 docs/dev/interface.md). Release binaries always embed it: a binary without it fails.
";

/// The target triples of the release archives (release.yml's build matrix), for
/// `cargo xtask sbom`.
pub fn release_triples() -> [&'static str; 4] {
    [Target::Windows, Target::Linux, Target::MacArm64, Target::MacX64].map(Target::triple)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Target {
    Windows,
    Linux,
    /// macOS on Apple silicon.
    MacArm64,
    /// macOS on Intel.
    MacX64,
}

impl Target {
    fn triple(self) -> &'static str {
        match self {
            Target::Windows => "x86_64-pc-windows-msvc",
            Target::Linux => "x86_64-unknown-linux-gnu",
            Target::MacArm64 => "aarch64-apple-darwin",
            Target::MacX64 => "x86_64-apple-darwin",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Target::Windows => "windows-x64",
            Target::Linux => "linux-x64",
            Target::MacArm64 => "macos-arm64",
            Target::MacX64 => "macos-x64",
        }
    }
    /// The CLI's file name.
    fn cli(self) -> &'static str {
        match self {
            Target::Windows => "bicraft-cli.exe",
            Target::Linux | Target::MacArm64 | Target::MacX64 => "bicraft-cli",
        }
    }
    /// The desktop app's file name.
    fn app(self) -> &'static str {
        match self {
            Target::Windows => "bicraft.exe",
            Target::Linux | Target::MacArm64 | Target::MacX64 => "bicraft",
        }
    }
    /// Where the binaries sit in the archive: the top folder on Windows, `bin/` on Linux and
    /// macOS.
    fn bin_dir(self) -> &'static str {
        match self {
            Target::Windows => "",
            Target::Linux | Target::MacArm64 | Target::MacX64 => "bin/",
        }
    }
    /// Where the README, the licences and the MCP reference sit: the top folder on Windows,
    /// `share/doc/bicraft/` on Linux and macOS (the layout of an installation prefix).
    fn doc_dir(self) -> &'static str {
        match self {
            Target::Windows => "",
            Target::Linux | Target::MacArm64 | Target::MacX64 => "share/doc/bicraft/",
        }
    }
    /// Where a page of `docs/agents/` goes in the archive.
    fn agent_doc(self, page: &str) -> String {
        match self {
            Target::Windows => format!("docs/{page}"),
            Target::Linux | Target::MacArm64 | Target::MacX64 => format!("{}{page}", self.doc_dir()),
        }
    }
    /// The folder of BIcraft's `.pbiviz` visuals in the archive.
    fn visuals_dir(self) -> &'static str {
        match self {
            Target::Windows => "visuals/",
            Target::Linux | Target::MacArm64 | Target::MacX64 => "share/bicraft/visuals/",
        }
    }
    fn ext(self) -> &'static str {
        match self {
            Target::Windows => "zip",
            Target::Linux | Target::MacArm64 | Target::MacX64 => "tar.gz",
        }
    }
    fn host() -> Target {
        if cfg!(windows) {
            Target::Windows
        } else if cfg!(target_os = "macos") {
            Target::mac_host()
        } else {
            Target::Linux
        }
    }
    /// The macOS target of this machine's architecture (`--only macos`).
    fn mac_host() -> Target {
        if cfg!(target_arch = "x86_64") {
            Target::MacX64
        } else {
            Target::MacArm64
        }
    }
}

#[derive(Debug, PartialEq)]
struct Opts {
    out: Option<PathBuf>,
    only: Option<Target>,
    build: bool,
    smoke: bool,
    /// Linux programs may need a newer glibc than [`GLIBC`].
    any_glibc: bool,
    /// The browser app bundle (`cargo xtask webui` output) to embed.
    webui: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        out: None,
        only: None,
        build: true,
        smoke: true,
        any_glibc: false,
        webui: None,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => o.out = Some(PathBuf::from(it.next().ok_or("--out needs a folder")?)),
            "--only" => {
                o.only = Some(match it.next().map(String::as_str) {
                    Some("windows") => Target::Windows,
                    Some("linux") => Target::Linux,
                    Some("macos") => Target::mac_host(),
                    _ => return Err(format!("--only needs windows, linux or macos\n\n{USAGE}")),
                })
            }
            "--no-build" => o.build = false,
            "--no-smoke" => o.smoke = false,
            "--any-glibc" => o.any_glibc = true,
            "--webui" => o.webui = Some(PathBuf::from(it.next().ok_or("--webui needs a folder")?)),
            "-h" | "--help" => return Err(USAGE.to_owned()),
            other => return Err(format!("dist: unknown argument `{other}`\n\n{USAGE}")),
        }
    }
    Ok(o)
}

fn default_out() -> Result<PathBuf, String> {
    if let Some(d) = bicraft_env::var_os("BICRAFT_DIST_DIR").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(d));
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|d| !d.is_empty())
        .ok_or("dist: no home folder; pass --out DIR")?;
    Ok(PathBuf::from(home).join("bicraft-dist"))
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let mut opts = parse(args)?;
    let out = match &opts.out {
        Some(o) => o.clone(),
        None => default_out()?,
    };
    let root = super::root();
    if out.starts_with(&root) {
        return Err(format!(
            "dist: the output folder {} is inside the repository; pick one outside it",
            out.display()
        ));
    }
    std::fs::create_dir_all(&out).map_err(|e| format!("dist: {}: {e}", out.display()))?;
    let meta = super::metadata()?;
    let version = cli_version(&meta)?;
    let target_dir = meta
        .get("target_directory")
        .and_then(serde_json::Value::as_str)
        .map(PathBuf::from)
        .ok_or("cargo metadata: no target_directory")?;

    // the browser app (docs/dev/interface.md, "Building and embedding"): built once, embedded in every release binary
    if opts.build && opts.webui.is_none() {
        let opt = super::webui::named_wasm_opt().is_some();
        opts.webui = Some(super::webui::bundle(Some(target_dir.join("webui-dist")), opt)?);
    }
    let targets = match opts.only {
        Some(t) => vec![t],
        None if cfg!(windows) => vec![Target::Windows, Target::Linux],
        None => {
            let host = Target::host();
            eprintln!(
                "dist: the Windows archive needs a Windows host (MSVC); building {} only",
                host.label()
            );
            vec![host]
        }
    };
    for t in targets {
        if t == Target::host() {
            package(t, &opts, &out, &version, &target_dir)?;
        } else if t == Target::Linux && cfg!(windows) {
            in_wsl(&opts, &out)?;
        } else {
            let on = match t {
                Target::Windows => "Windows",
                Target::Linux => "Linux, or from Windows through WSL",
                Target::MacArm64 | Target::MacX64 => "a Mac of that architecture",
            };
            return Err(format!(
                "dist: the {} archive can only be built on {on}",
                t.label()
            ));
        }
    }
    let sums = write_sums(&out, &version)?;
    println!("\n{}:", out.display());
    for (hash, name, size) in &sums {
        println!("  {name}  {size} bytes  sha256 {hash}");
    }
    println!("  SHA256SUMS");
    Ok(())
}

fn cli_version(meta: &serde_json::Value) -> Result<String, String> {
    meta.get("packages")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .find(|p| p.get("name").and_then(serde_json::Value::as_str) == Some("bicraft-cli"))
        .and_then(|p| p.get("version")?.as_str())
        .map(str::to_owned)
        .ok_or_else(|| "cargo metadata: no bicraft-cli package".to_owned())
}

/// Runs `cargo xtask dist --only linux` inside WSL Ubuntu.
fn in_wsl(opts: &Opts, out: &Path) -> Result<(), String> {
    let repo = super::wsl::to_wsl_path(&super::root().to_string_lossy())?;
    let out = super::wsl::to_wsl_path(&out.to_string_lossy())?;
    // WSL's Ubuntu is often newer than the release's: this archive is for local use
    // (docs/dev/releasing.md), its README says the glibc it needs
    let mut args = vec!["dist".to_owned(), "--only".into(), "linux".into()];
    args.push("--any-glibc".into());
    args.extend(["--out".to_owned(), out]);
    if !opts.build {
        args.push("--no-build".into());
    }
    if !opts.smoke {
        args.push("--no-smoke".into());
    }
    if let Some(w) = &opts.webui {
        args.extend([
            "--webui".to_owned(),
            super::wsl::to_wsl_path(&w.to_string_lossy())?,
        ]);
    }
    let script = super::wsl::script_args(&repo, &args);
    eprintln!("$ wsl.exe -d Ubuntu -- bash -lc {script}");
    let mut c = Command::new("wsl.exe");
    c.args(["-d", "Ubuntu", "--exec", "bash", "-lc", &script]);
    c.env_remove("CARGO_TARGET_DIR");
    super::run(c, "wsl (dist --only linux)")
}

/// The arguments of `cargo` that build `program` for a release. Both packages are named each time, so
/// that the crates they share have the same features and are compiled once.
fn build_args(t: Target, program: &'static str) -> [&'static str; 12] {
    [
        "build",
        "--profile",
        "dist",
        "--locked",
        "-p",
        "bicraft-cli",
        "-p",
        "bicraft-desktop",
        "--bin",
        program,
        "--target",
        t.triple(),
    ]
}

/// Builds one of the two programs. They are built one after the other: the last step of each, the
/// optimization of the whole program at once, holds gigabytes, and both at the same time do not
/// fit in 16 GB, what a runner of the release workflow has (docs/dev/releasing.md, "Building a release").
fn build_program(t: Target, opts: &Opts, program: &'static str) -> Result<(), String> {
    let args = build_args(t, program);
    let mut c = super::cargo();
    c.args(args);
    if let Some(w) = &opts.webui {
        // the browser app is part of every release binary (docs/dev/interface.md, "Building and embedding")
        c.env("BICRAFT_WEBUI_DIR", w);
    }
    c.env("BICRAFT_REQUIRE_WEBUI", "1");
    if t == Target::Windows {
        // the icon and version information must be in the release executable
        c.env("BICRAFT_REQUIRE_WINRES", "1");
        // Static CRT: without it the binaries need the Visual C++ runtime (VCRUNTIME140.dll),
        // which a fresh Windows does not have. Applies to the target artifacts only.
        c.env(WINDOWS_RUSTFLAGS.0, WINDOWS_RUSTFLAGS.1);
    }
    if t == Target::Linux {
        // the AppImage's own libraries are found next to the programs (dist/libs.rs)
        c.env(LINUX_RUSTFLAGS.0, LINUX_RUSTFLAGS.1);
    }
    super::run(c, &format!("cargo {}", args.join(" ")))
}

/// Builds (unless `--no-build`), packages and smoke-tests the archive of the host target.
fn package(t: Target, opts: &Opts, out: &Path, version: &str, target_dir: &Path) -> Result<(), String> {
    if opts.build {
        for program in ["bicraft-cli", "bicraft"] {
            build_program(t, opts, program)?;
        }
    }
    let built = target_dir.join(t.triple()).join("dist");
    let read_bin = |name: &str| {
        let path = built.join(name);
        std::fs::read(&path).map(|b| (path.clone(), b)).map_err(|e| {
            format!(
                "dist: {}: {e} (build it first or drop --no-build)",
                path.display()
            )
        })
    };
    let (cli_path, cli) = read_bin(t.cli())?;
    let (app_path, app) = read_bin(t.app())?;
    eprintln!("dist: {} is {} bytes", cli_path.display(), cli.len());
    eprintln!("dist: {} is {} bytes", app_path.display(), app.len());
    let version_line = version_of(&cli_path)?;
    if !super::webui::binary_embeds(&cli_path)? {
        return Err(format!(
            "dist: {} has no browser app (build it with BICRAFT_WEBUI_DIR, docs/dev/interface.md)",
            cli_path.display()
        ));
    }
    if !version_line.starts_with(&format!("bicraft-cli {version}")) {
        return Err(format!(
            "dist: {} reports `{version_line}`, expected bicraft-cli {version}",
            cli_path.display()
        ));
    }
    let app_line = version_of(&app_path)?;
    if !app_line.starts_with(&format!("bicraft {version}")) {
        return Err(format!(
            "dist: {} reports `{app_line}`, expected bicraft {version}",
            app_path.display()
        ));
    }

    let requires = match t {
        Target::Windows => {
            "Windows 10 or later, x64. Nothing else to install: the C runtime is linked statically."
                .to_owned()
        }
        Target::Linux => {
            let floor = glibc_floor(&cli).max(glibc_floor(&app));
            if !opts.any_glibc {
                glibc_within(floor)?;
            }
            let libc = match floor {
                Some((maj, min)) => {
                    eprintln!("dist: the binaries need glibc >= {maj}.{min} (their symbol versions)");
                    format!("glibc {maj}.{min} or later (`ldd --version` prints yours)")
                }
                None => "glibc".to_owned(),
            };
            format!(
                "Linux x64 with {libc}; musl-based distributions (Alpine) are not supported. \
                 `bicraft-cli` needs nothing else. The desktop app `bicraft` also needs a graphical \
                 session (Wayland with libxkbcommon, or X11 with libxkbcommon-x11, libXcursor, libXi \
                 and libX11-xcb) and a Vulkan or OpenGL (EGL) driver, which it loads at start; it \
                 names the packages to install when one of these libraries is missing. The AppImage \
                 carries most of them."
            )
        }
        Target::MacArm64 | Target::MacX64 => {
            let cpu = if t == Target::MacArm64 {
                "Apple silicon (arm64)"
            } else {
                "an Intel processor (x64)"
            };
            format!(
                "macOS on {cpu}. The desktop app `bicraft` needs macOS 11 (Big Sur) or later; \
                 `bicraft-cli` also runs on older releases that Rust's `{}` target supports. \
                 Nothing else to install. The programs are not signed with an Apple Developer ID \
                 nor notarized: macOS blocks their first run until you allow it (see Install).",
                t.triple()
            )
        }
    };

    let root = super::root();
    let read = |rel: &str| std::fs::read(root.join(rel)).map_err(|e| format!("dist: {rel}: {e}"));
    let file = |path: &str, data: Vec<u8>, exec: bool| Entry {
        path: path.to_owned(),
        data,
        exec,
    };
    let bin = t.bin_dir();
    let doc = t.doc_dir();
    let mut entries = vec![
        file(&format!("{bin}{}", t.app()), app, true),
        file(&format!("{bin}{}", t.cli()), cli, true),
        match t {
            Target::Windows => file(
                "install.ps1",
                include_bytes!("../../../packaging/windows/install.ps1").to_vec(),
                false,
            ),
            Target::Linux => file(
                "install.sh",
                include_bytes!("../../../packaging/linux/install.sh").to_vec(),
                true,
            ),
            Target::MacArm64 | Target::MacX64 => file(
                "install.sh",
                include_bytes!("../../../packaging/macos/install.sh").to_vec(),
                true,
            ),
        },
    ];
    if t == Target::Linux {
        entries.extend(linux_integration(version)?);
    }
    entries.push(file(
        &format!("{doc}README.md"),
        readme(t, version, &version_line, &requires).into_bytes(),
        false,
    ));
    for name in [
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "NOTICE",
        "THIRD_PARTY_NOTICES.md",
    ] {
        entries.push(file(&format!("{doc}{name}"), read(name)?, false));
    }
    let crates_md = third_party_crates(t, version)?;
    entries.push(file(
        &format!("{doc}THIRD_PARTY_CRATES.md"),
        crates_md.into_bytes(),
        false,
    ));
    for (src, dest) in BUNDLED_LICENSES {
        entries.push(file(&format!("{doc}{dest}"), read(src)?, false));
    }
    // what an agent without the internet needs: how to work, and each command's parameters beside
    for page in AGENT_DOCS {
        let text = String::from_utf8(read(&format!("{AGENTS}{page}"))?)
            .map_err(|e| format!("{AGENTS}{page}: {e}"))?;
        let text = shipped_page(&text, version);
        entries.push(file(&t.agent_doc(page), text.into_bytes(), false));
    }
    let (visuals, packages) = visual_entries(&cli_path, out, t)?;
    entries.extend(visuals);

    let top = format!("bicraft-{version}-{}", t.label());
    let bytes = match t {
        Target::Windows => archive::zip(&top, &entries)?,
        Target::Linux | Target::MacArm64 | Target::MacX64 => archive::tar_gz(&top, &entries)?,
    };
    let name = format!("{top}.{}", t.ext());
    let path = out.join(&name);
    let tmp = out.join(format!("{name}.part"));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("dist: {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("dist: {}: {e}", path.display()))?;
    eprintln!("dist: wrote {} ({} bytes)", path.display(), bytes.len());
    // each visual as a download of its own (docs/visuals.md); the same bytes on every system, so
    // one archive's run writes them
    if t == Target::Linux {
        let licences = ["LICENSE-MIT", "LICENSE-APACHE"]
            .into_iter()
            .map(|n| Ok((n.to_owned(), read(n)?)))
            .collect::<Result<Vec<_>, String>>()?;
        visuals::write(out, &visuals::downloads(packages, licences)?)?;
    }
    // the same files as an AppImage, next to the archive (docs/dev/interface.md, "Linux and the AppImage")
    let appimage = match t {
        Target::Linux => Some(appimage::write(
            &entries,
            version,
            out,
            &target_dir.join("appimage"),
        )?),
        Target::Windows | Target::MacArm64 | Target::MacX64 => None,
    };

    if opts.smoke {
        smoke::run(t, &path, appimage.as_deref(), out, &top, version)?;
    }
    Ok(())
}

/// The freedesktop application id of the Linux archive's files (`DESKTOP_ID` of
/// apps/bicraft-desktop/src/register.rs, the window's Wayland app id).
pub(crate) const APP_ID: &str = "io.github.digorpeptra.bicraft";

/// The hicolor icon sizes drawn from the app icon (those the desktop app embeds on Windows).
const ICON_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// The app icon, the files the desktop app's build draws the Windows icon from.
const ICON_SVG: &str = "assets/logo/bicraft-icon.svg";
/// Its plainer drawing, for 24 pixels and less.
const SMALL_ICON_SVG: &str = "assets/logo/bicraft-icon-small.svg";

/// The Linux desktop integration under `share/`: the menu entry, the icons (drawn from the app
/// icon at packaging time, no committed PNG), the file types and the AppStream metadata.
fn linux_integration(version: &str) -> Result<Vec<Entry>, String> {
    let read = |svg: &str| std::fs::read(super::root().join(svg)).map_err(|e| format!("dist: {svg}: {e}"));
    let (svg, small) = (read(ICON_SVG)?, read(SMALL_ICON_SVG)?);
    let file = |path: String, data: Vec<u8>| Entry {
        path,
        data,
        exec: false,
    };
    let mut entries = vec![
        file(
            format!("share/applications/{APP_ID}.desktop"),
            include_bytes!("../../../packaging/linux/bicraft.desktop").to_vec(),
        ),
        file(
            format!("share/mime/packages/{APP_ID}.xml"),
            include_bytes!("../../../packaging/linux/bicraft-mime.xml").to_vec(),
        ),
        file(
            format!("share/metainfo/{APP_ID}.metainfo.xml"),
            include_str!("../../../packaging/linux/bicraft.metainfo.xml")
                .replace("@VERSION@", version)
                .into_bytes(),
        ),
    ];
    for size in ICON_SIZES {
        entries.push(file(
            format!("share/icons/hicolor/{size}x{size}/apps/{APP_ID}.png"),
            icon_png(if size <= 24 { &small } else { &svg }, size)?,
        ));
    }
    entries.push(file(
        format!("share/icons/hicolor/scalable/apps/{APP_ID}.svg"),
        svg,
    ));
    Ok(entries)
}

/// The SVG drawn at `size` × `size` pixels, as PNG.
fn icon_png(svg: &[u8], size: u32) -> Result<Vec<u8>, String> {
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default())
        .map_err(|e| format!("dist: {ICON_SVG}: {e}"))?;
    let mut pm = tiny_skia::Pixmap::new(size, size).ok_or_else(|| format!("dist: icon size {size}"))?;
    let s = tree.size();
    let t = tiny_skia::Transform::from_scale(size as f32 / s.width(), size as f32 / s.height());
    resvg::render(&tree, t, &mut pm.as_mut());
    pm.encode_png().map_err(|e| format!("dist: icon {size} px: {e}"))
}

/// Files as name and bytes.
type NamedFiles = Vec<(String, Vec<u8>)>;

/// BIcraft's own visuals as `.pbiviz` files under the visuals folder (ROADMAP M12.5): written by the
/// release binary itself (`visual export --all`), with a README naming their sources. Also each
/// visual's name and package, for [`visuals::downloads`].
fn visual_entries(bin: &Path, out: &Path, t: Target) -> Result<(Vec<Entry>, NamedFiles), String> {
    let dir = out.join(format!(".visuals-{}", t.label()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("dist: {}: {e}", dir.display()))?;
    }
    let o = Command::new(bin)
        .args(["visual", "export", "--all", "--out"])
        .arg(&dir)
        .output()
        .map_err(|e| format!("dist: {} visual export: {e}", bin.display()))?;
    if !o.status.success() {
        return Err(format!(
            "dist: {} visual export --all failed: {}",
            bin.display(),
            String::from_utf8_lossy(&o.stderr)
        ));
    }
    let answer: serde_json::Value =
        serde_json::from_slice(&o.stdout).map_err(|e| format!("dist: visual export printed no JSON: {e}"))?;
    let listed = answer
        .get("files")
        .and_then(serde_json::Value::as_array)
        .filter(|l| !l.is_empty())
        .ok_or_else(|| format!("dist: visual export answered {answer}"))?;
    let text = |v: &serde_json::Value, k: &str| {
        v.get(k)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("dist: visual export: a file without `{k}`: {v}"))
    };
    let mut rows = Vec::new();
    let mut entries = Vec::new();
    let mut packages = Vec::new();
    for f in listed {
        let path = PathBuf::from(text(f, "path")?);
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| format!("dist: visual export: no file name in {}", path.display()))?;
        let data = std::fs::read(&path).map_err(|e| format!("dist: {}: {e}", path.display()))?;
        if !data.starts_with(b"PK") {
            return Err(format!("dist: {} is not a .pbiviz package", path.display()));
        }
        rows.push((name.clone(), text(f, "display_name")?, text(f, "version")?));
        packages.push((text(f, "name")?, data.clone()));
        entries.push(Entry {
            path: format!("{}{name}", t.visuals_dir()),
            data,
            exec: false,
        });
    }
    std::fs::remove_dir_all(&dir).map_err(|e| format!("dist: {}: {e}", dir.display()))?;
    eprintln!("dist: {} visuals under {}", entries.len(), t.visuals_dir());
    entries.push(Entry {
        path: format!("{}README.md", t.visuals_dir()),
        data: visuals_readme(&rows).into_bytes(),
        exec: false,
    });
    Ok((entries, packages))
}

/// `visuals/README.md`: each file with its visual and version, and where its sources are.
fn visuals_readme(rows: &[(String, String, String)]) -> String {
    let mut table = String::from("| File | Visual | Version |\n|---|---|---|\n");
    for (file, name, version) in rows {
        table.push_str(&format!("| `{file}` | {name} | {version} |\n"));
    }
    format!(
        "# BIcraft's visuals\n\n\
         The Power BI custom visuals BIcraft writes itself, as `.pbiviz` packages: the same bytes \
         BIcraft embeds in a report, written by `bicraft-cli visual export --all`. Import one in Power BI \
         Desktop with the Visualizations pane's \"…\" › Import a visual from a file, or upload it as \
         an organizational visual. They are not published on the Microsoft Marketplace (AppSource).\n\n\
         {table}\n\
         ## Sources\n\n\
         Their TypeScript sources are in the BIcraft repository, under bicraft's license (MIT OR \
         Apache-2.0, at your option): `crates/engine/src/spec_visual/` (the Spec visual), \
         `crates/engine/src/bvis/` (histogram, bullet chart, box plot, dumbbell), \
         `crates/engine/src/chart_pack/` (organization chart, Venn, Marimekko, calendar heatmap, Sankey, Scatter+, Line / Area+, Waterfall+, Gauge / KPI+, Map, Ring), \
         `crates/engine/src/table_pack/` (card, list slicer, matrix) and \
         the runtime they share, `crates/engine/src/visual_runtime/`. bicraft compiles them itself \
         (`bicraft-cli visual export NAME` writes one again).\n"
    )
}

/// Per-target rustflags of the Windows build: the C runtime linked statically.
const WINDOWS_RUSTFLAGS: (&str, &str) = (
    "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS",
    "-C target-feature=+crt-static",
);

/// Per-target rustflags of the Linux build: a program looks for libraries in `../window-libs`
/// before the system's folders. Only the AppImage's second copy of the app has that folder
/// ([`libs`]); everywhere else the system's are used. The old tag (`DT_RPATH`, not `DT_RUNPATH`)
/// also covers what those libraries need themselves.
const LINUX_RUSTFLAGS: (&str, &str) = (
    "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
    "-C link-arg=-Wl,--disable-new-dtags -C link-arg=-Wl,-rpath,$ORIGIN/../window-libs",
);

/// License files of the data bundled in the binary: `(repository path, archive path)`.
/// THIRD_PARTY_NOTICES.md describes each one. The archive path is also a committed copy at the
/// repository root (`licenses/`, shipped in the container image); `cargo xtask docs` checks
/// that each copy equals its source.
pub(crate) const BUNDLED_LICENSES: &[(&str, &str)] = &[
    (
        "crates/xpress9/LICENSE-MIT-microsoft-xpress9",
        "licenses/xpress9/LICENSE-MIT-microsoft-xpress9",
    ),
    (
        "crates/render/fonts/OFL-Selawik.txt",
        "licenses/selawik-font/OFL-Selawik.txt",
    ),
    (
        "crates/ui/fonts/OFL-NotoSansSymbols2.txt",
        "licenses/noto-sans-symbols2/OFL-NotoSansSymbols2.txt",
    ),
    (
        "crates/render/fonts/OFL-NotoSans.txt",
        "licenses/noto-sans/OFL-NotoSans.txt",
    ),
    (
        "crates/render/fonts/OFL-NotoSansMath.txt",
        "licenses/noto-sans-math/OFL-NotoSansMath.txt",
    ),
    (
        "crates/render/fonts/OFL-NotoSansSymbols.txt",
        "licenses/noto-sans-symbols/OFL-NotoSansSymbols.txt",
    ),
    (
        "crates/render/fonts/OFL-NotoEmoji.txt",
        "licenses/noto-emoji/OFL-NotoEmoji.txt",
    ),
    (
        "crates/render/fonts/carlito/OFL-Carlito.txt",
        "licenses/carlito/OFL-Carlito.txt",
    ),
    (
        "crates/render/fonts/thai/OFL-NotoSansThai.txt",
        "licenses/noto-sans-thai/OFL-NotoSansThai.txt",
    ),
    (
        "crates/render/fonts/emoji/OFL-NotoColorEmoji.txt",
        "licenses/noto-color-emoji/OFL-NotoColorEmoji.txt",
    ),
    (
        "crates/render/fonts/office/OFL-Arimo.txt",
        "licenses/arimo/OFL-Arimo.txt",
    ),
    (
        "crates/render/fonts/office/OFL-Tinos.txt",
        "licenses/tinos/OFL-Tinos.txt",
    ),
    (
        "crates/render/fonts/office/OFL-Cousine.txt",
        "licenses/cousine/OFL-Cousine.txt",
    ),
    (
        "crates/render/fonts/office/OFL-Caladea.txt",
        "licenses/caladea/OFL-Caladea.txt",
    ),
    (
        "crates/render/fonts/office/OFL-Gelasio.txt",
        "licenses/gelasio/OFL-Gelasio.txt",
    ),
    ("crates/bpa/rules/LICENSE", "licenses/bpa-rules/LICENSE"),
    ("crates/bpa/rules/SOURCE.txt", "licenses/bpa-rules/SOURCE.txt"),
    ("crates/pbir/schemas/LICENSE", "licenses/pbir-schemas/LICENSE"),
    (
        "crates/pbir/schemas/SOURCE.txt",
        "licenses/pbir-schemas/SOURCE.txt",
    ),
    (
        "crates/visuals/schemas/LICENSE",
        "licenses/report-theme-schema/LICENSE",
    ),
    (
        "crates/visuals/schemas/SOURCE.txt",
        "licenses/report-theme-schema/SOURCE.txt",
    ),
    (
        "crates/locale/LICENSE-UNICODE",
        "licenses/unicode-cldr/LICENSE-UNICODE",
    ),
    ("crates/locale/SOURCE.txt", "licenses/unicode-cldr/SOURCE.txt"),
    ("crates/render/LICENSE-BSD-d3", "licenses/d3/LICENSE-BSD-d3"),
    (
        "crates/render/LICENSE-BSD-d3-array",
        "licenses/d3/LICENSE-BSD-d3-array",
    ),
    (
        "crates/data/LICENSE-MIT-dashcraft",
        "licenses/dashcraft/LICENSE-MIT-dashcraft",
    ),
    (
        "crates/ui/LICENSE-MIT-deckcraft",
        "licenses/deckcraft/LICENSE-MIT-deckcraft",
    ),
    ("crates/lucide/vendor/LICENSE", "licenses/lucide/LICENSE"),
    ("crates/lucide/vendor/SOURCE.txt", "licenses/lucide/SOURCE.txt"),
    // the C library under TLS and signatures (crate aws-lc-sys), compiled into the programs
    ("crates/http/LICENSE-aws-lc", "licenses/aws-lc/LICENSE"),
    // the C library that allocates the Linux programs' memory (crate libmimalloc-sys)
    (
        "apps/bicraft-cli/LICENSE-MIT-mimalloc",
        "licenses/mimalloc/LICENSE-MIT-mimalloc",
    ),
];

/// The oldest glibc the Linux release runs on, as documented (docs/dev/interface.md, "What each distribution
/// needs"): that of Ubuntu 22.04, which release.yml builds on.
const GLIBC: (u32, u32) = (2, 35);

/// Err when programs whose [`glibc_floor`] is `floor` need a newer glibc than [`GLIBC`].
fn glibc_within(floor: Option<(u32, u32)>) -> Result<(), String> {
    match floor {
        Some((maj, min)) if (maj, min) > GLIBC => Err(format!(
            "dist: the programs need glibc {maj}.{min}, newer than the documented {}.{}: build on Ubuntu \
             22.04 as the release does, or pass --any-glibc for an archive of your own (docs/dev/releasing.md)",
            GLIBC.0, GLIBC.1
        )),
        _ => Ok(()),
    }
}

/// Highest `GLIBC_x.y` symbol version named in an ELF binary: the oldest glibc it runs on.
/// A scan of the version strings (`.dynstr`), so an upper bound when some are weak references.
fn glibc_floor(binary: &[u8]) -> Option<(u32, u32)> {
    let tag = b"GLIBC_";
    let mut best = None;
    let mut i = 0;
    while let Some(pos) = binary.get(i..)?.windows(tag.len()).position(|w| w == tag) {
        let start = i + pos + tag.len();
        let digits: Vec<u8> = binary
            .get(start..)
            .unwrap_or_default()
            .iter()
            .take(12)
            .take_while(|b| b.is_ascii_digit() || **b == b'.')
            .copied()
            .collect();
        let text = String::from_utf8_lossy(&digits);
        let mut parts = text.split('.').map(str::parse::<u32>);
        if let (Some(Ok(maj)), Some(Ok(min))) = (parts.next(), parts.next()) {
            best = best.max(Some((maj, min)));
        }
        i = start;
    }
    best
}

/// First line of `bin --version`.
fn version_of(bin: &Path) -> Result<String, String> {
    let o = Command::new(bin)
        .arg("--version")
        .output()
        .map_err(|e| format!("dist: {}: {e}", bin.display()))?;
    if !o.status.success() {
        return Err(format!("dist: {} --version failed", bin.display()));
    }
    Ok(String::from_utf8_lossy(&o.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned())
}

fn third_party_crates(t: Target, version: &str) -> Result<String, String> {
    let out = super::cargo()
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--filter-platform",
            t.triple(),
        ])
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let meta: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: bad JSON: {e}"))?;
    // both binaries ship in both archives: the union of their graphs
    let mut crates = notices::crates(&meta, "bicraft-cli")?;
    for k in notices::crates(&meta, "bicraft-desktop")? {
        if !crates.iter().any(|c| c.name == k.name && c.version == k.version) {
            crates.push(k);
        }
    }
    crates.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Ok(notices::render(&crates, version, t.triple()))
}

/// Writes `SHA256SUMS` for every archive of `version` and the visuals' downloads in `out`; returns `(hash, name, size)`.
fn write_sums(out: &Path, version: &str) -> Result<Vec<(String, String, usize)>, String> {
    let prefix = format!("bicraft-{version}-");
    let mut names: Vec<String> = std::fs::read_dir(out)
        .map_err(|e| format!("dist: {}: {e}", out.display()))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| {
            let archive =
                n.starts_with(&prefix) && [".zip", ".tar.gz", ".AppImage"].iter().any(|x| n.ends_with(x));
            archive || visuals::is_download(n)
        })
        .collect();
    names.sort();
    let mut rows = Vec::new();
    let mut text = String::new();
    for n in names {
        let data = std::fs::read(out.join(&n)).map_err(|e| format!("dist: {n}: {e}"))?;
        let hash = sha256::hex(&data);
        text.push_str(&format!("{hash}  {n}\n"));
        rows.push((hash, n, data.len()));
    }
    std::fs::write(out.join("SHA256SUMS"), text).map_err(|e| format!("dist: SHA256SUMS: {e}"))?;
    Ok(rows)
}

/// Where the pages an archive ships for agents are in the repository, and their names.
const AGENTS: &str = "docs/agents/";
const AGENT_DOCS: [&str; 2] = ["mcp.md", "commands.md"];

/// A page of [`AGENTS`] as an archive holds it: a link to a page that is not beside it there leads to this
/// version in the public repository.
fn shipped_page(text: &str, version: &str) -> String {
    let prose: std::collections::HashMap<usize, &str> =
        crate::plan_check::prose_lines(text).into_iter().collect();
    let mut out = String::with_capacity(text.len());
    for (i, line) in text.lines().enumerate() {
        let mut line = line.to_owned();
        if prose.contains_key(&(i + 1)) {
            let targets: std::collections::BTreeSet<String> =
                crate::plan_check::link_targets(&line).into_iter().collect();
            for target in targets {
                if let Some(url) = public_link(&target, version) {
                    line = line.replace(&format!("]({target})"), &format!("]({url})"));
                }
            }
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// The address of `target`, a link of a page of [`AGENTS`], in the public repository; `None` when it holds
/// as it is: an address, a section of the page, a page shipped beside.
fn public_link(target: &str, version: &str) -> Option<String> {
    let (page, section) = match target.split_once('#') {
        Some((p, s)) => (p, format!("#{s}")),
        None => (target, String::new()),
    };
    if page.is_empty() || page.contains(':') || AGENT_DOCS.contains(&page) {
        return None;
    }
    let path = crate::plan_check::resolve(AGENTS, page)?;
    let kind = if page.ends_with('/') { "tree" } else { "blob" };
    Some(format!(
        "{}/{kind}/v{version}/{path}{section}",
        env!("CARGO_PKG_REPOSITORY")
    ))
}

/// The README.md of an archive: at the top on Windows, in `share/doc/bicraft/` on Linux and
/// macOS.
fn readme(t: Target, version: &str, version_line: &str, requires: &str) -> String {
    let (contents, install, path_bin, mcp_link, check) = match t {
        Target::Windows => (
            "| `bicraft.exe` | the desktop app: a native report reader and editor; \
             `bicraft.exe --register` adds a Start menu entry and Open with, for your user only |\n\
             | `bicraft-cli.exe` | the command-line tool and the MCP server for agents |\n\
             | `install.ps1` | copies both programs to a user folder (see below) |\n\
             | `docs/mcp.md`, `docs/commands.md` | the MCP server for agents, and the parameters of every command |\n\
             | `visuals/` | BIcraft's Power BI visuals as `.pbiviz` files, for Desktop's Import a visual from a file (their TypeScript sources are in the BIcraft repository: `visuals/README.md`) |\n\
             | `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE` | bicraft's license (MIT OR Apache-2.0, at your option) and required notices |\n\
             | `THIRD_PARTY_NOTICES.md`, `licenses/` | data bundled in the binaries (XPress9 port, fonts, JSON schemas, best-practice rules, CLDR) and their licenses |\n\
             | `THIRD_PARTY_CRATES.md` | the Rust crates compiled in, with their license texts |\n",
            "The programs run from anywhere; installing only copies them.\n\n\
             ```powershell\n\
             powershell -ExecutionPolicy Bypass -File .\\install.ps1                  # to %LOCALAPPDATA%\\bicraft\\bin\n\
             powershell -ExecutionPolicy Bypass -File .\\install.ps1 -Destination D:\\tools\n\
             ```\n\n\
             The script never changes `PATH`, the registry or any configuration: it prints how to add \
             the folder to `PATH` when it is not there.",
            "C:\\\\Users\\\\you\\\\AppData\\\\Local\\\\bicraft\\\\bin\\\\bicraft-cli.exe",
            "docs/mcp.md",
            "```powershell\nGet-FileHash .\\bicraft-VERSION-windows-x64.zip -Algorithm SHA256   # compare with SHA256SUMS\n```",
        ),
        Target::Linux => (
            "Paths from the archive's top folder.\n\n\
             | File | |\n|---|---|\n\
             | `bin/bicraft` | the desktop app: a native report reader and editor |\n\
             | `bin/bicraft-cli` | the command-line tool and the MCP server for agents |\n\
             | `install.sh` | installs everything below under a prefix (see below) |\n\
             | `share/applications/`, `share/icons/hicolor/`, `share/mime/packages/`, `share/metainfo/` | the menu entry, the icons, the file types (.pbix, .pbit, .pbip) and the AppStream metadata of the desktop app |\n\
             | `share/doc/bicraft/` | this README, `mcp.md` and `commands.md` (the MCP server for agents, and the parameters of every command), bicraft's license (`LICENSE-MIT`, `LICENSE-APACHE`, MIT OR Apache-2.0 at your option), `NOTICE`, `THIRD_PARTY_NOTICES.md` and `licenses/` (data bundled in the binaries and their licenses), `THIRD_PARTY_CRATES.md` (the Rust crates compiled in, with their license texts) |\n\
             | `share/bicraft/visuals/` | BIcraft's Power BI visuals as `.pbiviz` files, for Desktop's Import a visual from a file (their TypeScript sources are in the BIcraft repository: `share/bicraft/visuals/README.md`) |\n",
            "The programs run from the extracted folder (`bin/bicraft`, `bin/bicraft-cli`); installing \
             copies `bin/` and `share/` under a prefix, so the app gets its menu entry, icon and file \
             types.\n\n\
             ```sh\n\
             ./install.sh               # under ~/.local (~/.local/bin, ~/.local/share)\n\
             ./install.sh /opt/bicraft  # under another prefix\n\
             ```\n\n\
             The script refreshes the menu and MIME caches of that prefix when their tools are \
             installed. It never changes `PATH`, default applications or any configuration: it prints \
             how to add `PREFIX/bin` to `PATH` when it is not there.",
            "/home/you/.local/bin/bicraft-cli",
            "mcp.md",
            "```sh\nsha256sum -c --ignore-missing SHA256SUMS\n```",
        ),
        Target::MacArm64 | Target::MacX64 => (
            "Paths from the archive's top folder.\n\n\
             | File | |\n|---|---|\n\
             | `bin/bicraft` | the desktop app: a native report reader and editor, started from a terminal (`bicraft Sales.pbix`) |\n\
             | `bin/bicraft-cli` | the command-line tool and the MCP server for agents |\n\
             | `install.sh` | copies `bin/` and `share/` under a prefix (see below) |\n\
             | `share/doc/bicraft/` | this README, `mcp.md` and `commands.md` (the MCP server for agents, and the parameters of every command), bicraft's license (`LICENSE-MIT`, `LICENSE-APACHE`, MIT OR Apache-2.0 at your option), `NOTICE`, `THIRD_PARTY_NOTICES.md` and `licenses/` (data bundled in the binaries and their licenses), `THIRD_PARTY_CRATES.md` (the Rust crates compiled in, with their license texts) |\n\
             | `share/bicraft/visuals/` | BIcraft's Power BI visuals as `.pbiviz` files, for Desktop's Import a visual from a file (their TypeScript sources are in the BIcraft repository: `share/bicraft/visuals/README.md`) |\n",
            "The programs are not signed with an Apple Developer ID nor notarized, so macOS \
             (Gatekeeper) refuses their first run when the archive came from a browser. Allow them \
             once, either way:\n\n\
             - in a terminal, from the extracted folder: `xattr -dr com.apple.quarantine .` \
             (removes the download mark from every file);\n\
             - or run `bin/bicraft-cli --version`, then System Settings › Privacy & Security › \
             Open Anyway, and run it again (the same for `bin/bicraft`); before macOS 15, a \
             right click › Open on the file in Finder does the same.\n\n\
             The programs run from the extracted folder (`bin/bicraft`, `bin/bicraft-cli`); \
             installing copies `bin/` and `share/` under a prefix.\n\n\
             ```sh\n\
             ./install.sh               # under ~/.local (~/.local/bin, ~/.local/share)\n\
             ./install.sh /opt/bicraft  # under another prefix\n\
             ```\n\n\
             The script never changes `PATH` or any configuration: it prints how to add \
             `PREFIX/bin` to `PATH` when it is not there. There is no `.app` bundle yet: start the \
             desktop app from a terminal.",
            "/Users/you/.local/bin/bicraft-cli",
            "mcp.md",
            "```sh\nshasum -a 256 -c --ignore-missing SHA256SUMS\n```",
        ),
    };
    let contents = match t {
        Target::Windows => format!("| File | |\n|---|---|\n{contents}"),
        Target::Linux | Target::MacArm64 | Target::MacX64 => contents.to_owned(),
    };
    let check = check.replace("VERSION", version);
    format!(
        "# BIcraft {version} ({label})\n\n\
         `{version_line}`\n\n\
         BIcraft creates, reads, modifies, validates and compiles Power BI files (PBIX, PBIT, PBIP, \
         PBIR, TMDL/TMSL, DAX) without Power BI Desktop. It ships two self-contained programs: \
         `bicraft`, the desktop app, and `bicraft-cli`, the command-line tool and MCP server for \
         agents.\n\n\
         ## Requirements\n\n\
         {requires}\n\n\
         ## Contents\n\n\
         {contents}\n\
         ## Install\n\n\
         {install}\n\n\
         ## Use\n\n\
         ```sh\nbicraft Sales.pbix                     # the desktop app\n\
         bicraft-cli --version\nbicraft-cli help\nbicraft-cli validate-model path/to/Model.pbip\n```\n\n\
         ## MCP server\n\n\
         `bicraft-cli mcp` serves the Model Context Protocol on stdio. Register it with a client by hand:\n\n\
         ```json\n{{\n  \"mcpServers\": {{\n    \"bicraft\": {{ \"command\": \"{path_bin}\", \"args\": [\"mcp\"] }}\n  }}\n}}\n```\n\n\
         or let bicraft write the entry: `bicraft-cli setup --dry-run` shows the plan, \
         `bicraft-cli setup --client claude_code --yes` applies it (also `claude_desktop`, `vscode`, \
         `cursor`, `codex`). The tools, clients and options are described in \
         [{mcp_link}]({mcp_link}).\n\n\
         ## Verify the download\n\n\
         `SHA256SUMS`, next to the archives, lists their SHA-256:\n\n\
         {check}\n",
        label = t.label(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn parses_options() {
        let o = parse(&s(&["--out", "D", "--only", "linux", "--no-smoke"])).unwrap();
        assert_eq!(o.out, Some(PathBuf::from("D")));
        assert_eq!(o.only, Some(Target::Linux));
        assert!(o.build && !o.smoke);
        assert!(parse(&s(&["--only", "mac"])).is_err());
        let m = parse(&s(&["--only", "macos"])).unwrap().only.unwrap();
        assert!(m.label().starts_with("macos-") && m.ext() == "tar.gz");
        assert!(parse(&s(&["--out"])).is_err());
        assert!(parse(&s(&["--bogus"])).is_err());
        assert_eq!(parse(&[]).unwrap().only, None);
    }

    /// Two programs in one build are optimized at the same time, which 16 GB do not hold; a build
    /// that names one package alone compiles the shared crates again, with other features.
    #[test]
    fn a_release_build_makes_one_program_with_the_features_of_both() {
        for program in ["bicraft-cli", "bicraft"] {
            let args = build_args(Target::Linux, program);
            let after = |flag: &str| {
                args.windows(2)
                    .filter(|w| w[0] == flag)
                    .map(|w| w[1])
                    .collect::<Vec<_>>()
            };
            assert_eq!(after("--bin"), [program]);
            assert_eq!(after("-p"), ["bicraft-cli", "bicraft-desktop"]);
        }
    }

    #[test]
    fn readme_names_the_right_files() {
        let w = readme(
            Target::Windows,
            "1.2.3",
            "bicraft-cli 1.2.3 (commit 0123456789ab)",
            "Win",
        );
        assert!(w.contains("install.ps1") && !w.contains("install.sh"));
        assert!(w.contains("bicraft.exe --register") && w.contains("`bicraft-cli.exe`"));
        assert!(w.contains("bicraft-1.2.3-windows-x64.zip"));
        assert!(w.contains("(commit 0123456789ab)"));
        let l = readme(Target::Linux, "1.2.3", "bicraft-cli 1.2.3", "glibc 2.34");
        assert!(l.contains("install.sh") && l.contains("sha256sum -c"));
        assert!(l.contains("`bin/bicraft`") && l.contains("`bin/bicraft-cli`") && !l.contains(".exe"));
        assert!(!l.contains("bicraft-desktop") && !w.contains("bicraft-desktop"));
        // the pages for agents are where the README and the installers say
        for page in AGENT_DOCS {
            let at = Target::Windows.agent_doc(page);
            assert!(w.contains(&format!("`{at}`")), "{at}");
            assert!(l.contains(&format!("`{page}`")), "{page}");
        }
        assert!(w.contains(&format!("]({})", Target::Windows.agent_doc("mcp.md"))));
        assert!(l.contains("[mcp.md](mcp.md)"));
        let install = include_str!("../../../packaging/windows/install.ps1");
        assert!(install.contains(&Target::Windows.agent_doc("mcp.md").replace('/', "\\")));
        assert!(l.contains("## Requirements\n\nglibc 2.34\n"));
        // The JSON sample is valid JSON.
        let json = l.split("```json\n").nth(1).and_then(|r| r.split("\n```").next());
        assert!(serde_json::from_str::<serde_json::Value>(json.unwrap()).is_ok());
        let json = w.split("```json\n").nth(1).and_then(|r| r.split("\n```").next());
        let v: serde_json::Value = serde_json::from_str(json.unwrap()).unwrap();
        assert!(
            v["mcpServers"]["bicraft"]["command"]
                .as_str()
                .unwrap()
                .ends_with("bicraft-cli.exe")
        );
    }

    #[test]
    fn a_shipped_page_leads_somewhere_without_the_repository() {
        let text = "[c](commands.md#x) [d](../dev/mcp.md#undo) [s](../../skills/)\n```\n[e](../a.md)\n```\n[h](#top) [w](https://a.b/c.md)\n";
        let got = shipped_page(text, "1.2.3");
        let at = |kind: &str, p: &str| format!("({}/{kind}/v1.2.3/{p})", env!("CARGO_PKG_REPOSITORY"));
        assert!(got.contains(&at("blob", "docs/dev/mcp.md#undo")), "{got}");
        assert!(got.contains(&at("tree", "skills")), "{got}");
        for kept in ["(commands.md#x)", "[e](../a.md)", "(#top)", "(https://a.b/c.md)"] {
            assert!(got.contains(kept), "{kept}: {got}");
        }
    }

    #[test]
    fn macos_readme_says_how_to_pass_gatekeeper() {
        for t in [Target::MacArm64, Target::MacX64] {
            let r = readme(t, "1.2.3", "bicraft-cli 1.2.3", "macOS");
            assert!(r.contains("xattr -dr com.apple.quarantine") && r.contains("Open Anyway"));
            assert!(
                r.contains("`bin/bicraft-cli`") && !r.contains(".exe") && !r.contains("share/applications")
            );
            assert!(r.contains("shasum -a 256 -c") && r.contains(t.label()));
            let json = r.split("```json\n").nth(1).and_then(|r| r.split("\n```").next());
            assert!(serde_json::from_str::<serde_json::Value>(json.unwrap()).is_ok());
        }
        assert_ne!(Target::MacArm64.triple(), Target::MacX64.triple());
        assert_ne!(Target::MacArm64.label(), Target::MacX64.label());
        let install = include_str!("../../../packaging/macos/install.sh");
        assert!(install.contains("bin/bicraft-cli") && !install.contains("share/applications"));
    }

    #[test]
    fn visuals_readme_lists_the_files_and_their_sources() {
        let r = visuals_readme(&[(
            "bicraftVennX.1.0.0.0.pbiviz".into(),
            "BIcraft Venn".into(),
            "1.0.0.0".into(),
        )]);
        assert!(r.contains("| `bicraftVennX.1.0.0.0.pbiviz` | BIcraft Venn | 1.0.0.0 |\n"));
        for dir in [
            "spec_visual",
            "bvis",
            "chart_pack",
            "table_pack",
            "visual_runtime",
        ] {
            let path = format!("crates/engine/src/{dir}/");
            assert!(r.contains(&path), "{dir}");
            assert!(crate::root().join(&path).is_dir(), "{path}");
        }
        assert!(readme(Target::Linux, "1", "bicraft-cli 1", "x").contains("`share/bicraft/visuals/`"));
        assert!(readme(Target::Windows, "1", "bicraft-cli 1", "x").contains("`visuals/`"));
    }

    #[test]
    fn linux_files_name_the_app_and_its_id() {
        // the window's app id (Wayland, X11) must be the one the menu entry and icons are named by
        let register =
            std::fs::read_to_string(crate::root().join("apps/bicraft-desktop/src/register.rs")).unwrap();
        assert!(register.contains(&format!("DESKTOP_ID: &str = \"{APP_ID}\"")));
        let entries = linux_integration("1.2.3").unwrap();
        let get = |p: &str| {
            entries
                .iter()
                .find(|e| e.path == p)
                .map(|e| String::from_utf8_lossy(&e.data).into_owned())
        };
        let desktop = get(&format!("share/applications/{APP_ID}.desktop")).unwrap();
        assert!(
            desktop.contains(
                "
Exec=bicraft %f
"
            ) && desktop.contains(&format!(
                "
Icon={APP_ID}
"
            ))
        );
        let metainfo = get(&format!("share/metainfo/{APP_ID}.metainfo.xml")).unwrap();
        assert!(
            metainfo.contains(&format!("<id>{APP_ID}</id>"))
                && metainfo.contains("<release version=\"1.2.3\"/>")
        );
        assert!(!metainfo.contains('@'));
        let mime = get(&format!("share/mime/packages/{APP_ID}.xml")).unwrap();
        for ext in ["pbix", "pbit", "pbip"] {
            assert!(
                mime.contains(&format!("pattern=\"*.{ext}\""))
                    && desktop.contains(&format!("application/x-{ext};"))
            );
        }
        // every hicolor size is a PNG of that size, plus the scalable SVG
        for size in ICON_SIZES {
            let png = entries
                .iter()
                .find(|e| e.path == format!("share/icons/hicolor/{size}x{size}/apps/{APP_ID}.png"))
                .unwrap();
            let pm = tiny_skia::Pixmap::decode_png(&png.data).unwrap();
            assert_eq!((pm.width(), pm.height()), (size, size));
            // the plainer drawing, without the frame along its edge, at 24 pixels and less
            let frame = (0..size / 8).any(|x| {
                pm.pixel(x, size / 2)
                    .is_some_and(|c| c.red() > 160 && c.blue() < 120)
            });
            assert_eq!(frame, size > 24, "{size}");
        }
        assert!(
            get(&format!("share/icons/hicolor/scalable/apps/{APP_ID}.svg"))
                .unwrap()
                .starts_with("<svg")
        );
        let install = include_str!("../../../packaging/linux/install.sh");
        assert!(install.contains(&format!("share/applications/{APP_ID}.desktop")));
    }

    #[test]
    fn glibc_floor_takes_the_highest_version() {
        let elf = b"\0GLIBC_2.2.5\0GLIBC_2.34\0atan2f\0GLIBC_2.43\0GLIBC_2.9\0GLIBC_PRIVATE\0";
        assert_eq!(glibc_floor(elf), Some((2, 43)));
        assert_eq!(glibc_floor(b"no versions"), None);
        assert_eq!(glibc_floor(b"GLIBC_"), None);
        assert_eq!(glibc_floor(b"xGLIBC_2."), None);
    }

    /// A release asking for a newer glibc than the documented one is refused, and the
    /// documentation gives the number the check goes by.
    #[test]
    fn the_programs_need_no_newer_glibc_than_documented() {
        let floor = |v: &str| glibc_floor(format!("\0GLIBC_2.2.5\0GLIBC_{v}\0").as_bytes());
        let (maj, min) = GLIBC;
        assert!(glibc_within(floor(&format!("{maj}.{min}"))).is_ok());
        // 2.4 is older than 2.35, whatever the order of the texts
        assert!(glibc_within(floor(&format!("{maj}.4"))).is_ok());
        let e = glibc_within(floor(&format!("{maj}.{}", min + 1))).unwrap_err();
        assert!(e.contains(&format!("{maj}.{}", min + 1)), "{e}");
        for doc in ["docs/desktop.md", "docs/dev/releasing.md"] {
            let text = std::fs::read_to_string(crate::root().join(doc)).unwrap();
            assert!(text.contains(&format!("glibc {maj}.{min} or later")), "{doc}");
        }
    }

    #[test]
    fn bundled_license_files_exist() {
        let root = crate::root();
        for (src, dest) in BUNDLED_LICENSES {
            assert!(root.join(src).is_file(), "{src}");
            assert!(dest.starts_with("licenses/"));
        }
        for f in [
            "LICENSE-MIT",
            "LICENSE-APACHE",
            "NOTICE",
            "THIRD_PARTY_NOTICES.md",
            "docs/agents/mcp.md",
            "docs/agents/commands.md",
        ] {
            assert!(root.join(f).is_file(), "{f}");
        }
    }

    #[test]
    fn sums_cover_this_version_only() {
        let dir = crate::tempdir::TempDir::new("xtask-dist-sums");
        std::fs::write(dir.join("bicraft-1.0.0-linux-x64.tar.gz"), b"abc").unwrap();
        std::fs::write(dir.join("bicraft-1.0.0-windows-x64.zip"), b"").unwrap();
        std::fs::write(dir.join("bicraft-1.0.0-x86_64.AppImage"), b"a").unwrap();
        std::fs::write(dir.join("bicraft-1.0.0-x86_64.AppImage.part"), b"x").unwrap();
        std::fs::write(dir.join("bicraft-0.9.0-linux-x64.tar.gz"), b"old").unwrap();
        std::fs::write(dir.join("BIcraft-Venn.pbiviz"), b"abc").unwrap();
        std::fs::write(dir.join("BIcraft-visuals.zip"), b"a").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        let rows = write_sums(&dir, "1.0.0").unwrap();
        let text = std::fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
        assert_eq!(rows.len(), 5);
        assert_eq!(
            text,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  BIcraft-Venn.pbiviz\n\
             ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb  BIcraft-visuals.zip\n\
             ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  bicraft-1.0.0-linux-x64.tar.gz\n\
             e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  bicraft-1.0.0-windows-x64.zip\n\
             ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb  bicraft-1.0.0-x86_64.AppImage\n"
        );
    }
}
