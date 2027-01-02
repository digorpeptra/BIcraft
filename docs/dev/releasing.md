# Release packaging

`cargo xtask dist` builds BIcraft's two release binaries and packs them into versioned archives,
on this machine:

- `bicraft` (`bicraft.exe`), the desktop app (`apps/bicraft-desktop`, [interface.md](interface.md));
- `bicraft-cli` (`bicraft-cli.exe`), the command-line tool and MCP server (`apps/bicraft-cli`,
  [mcp.md](mcp.md)).

The names and the Linux layout follow the sibling app DeckCraft. Nothing is uploaded: `dist` has
no release step. The GitHub workflow `.github/workflows/release.yml` runs the same `cargo xtask
dist` for a pushed `v*` tag and attaches the archives to a draft GitHub release
([below](#github-release-workflow)). The first release was v0.1.0 (2026-11-28); v0.2.0 and v0.3.0 (2026-12-02, the first with macOS)
and v0.4.0 (2026-12-04) followed.

## Building a release

What only Power BI Desktop can show is seen first, in one sitting on Windows:
[desktop-session.md](desktop-session.md).

1. Set the version in the workspace `Cargo.toml` (`[workspace.package] version`). Both programs
   take it from there; `bicraft-cli --version` prints it with the git commit the binary was built
   from, `bicraft --version` prints `bicraft <version>`.
2. Before the release, on an idle machine, compare the window's speed with the previous release's:
   `cargo xtask ui-speed --base <its commit or tag>` ([checks.md](checks.md#comparing-two-builds)),
   and look into every measure marked `SLOWER` (`--runs 5` to confirm one).
3. On Windows, from the repository:

   ```sh
   cargo xtask dist                       # both archives into ~/bicraft-dist
   cargo xtask dist --out D:\releases     # another folder (or set BICRAFT_DIST_DIR)
   cargo xtask dist --only windows        # one target
   cargo xtask dist --no-build            # repackage the release binaries already built
   cargo xtask dist --no-smoke            # skip the checks of the extracted archives
   ```

   The output folder must be outside the repository (a checkout in a synced folder would sync the
   archives).

What it does:

| Step | Windows archive | Linux archive |
|---|---|---|
| Build | `cargo build --profile dist --locked -p bicraft-cli -p bicraft-desktop --bin bicraft-cli --target x86_64-pc-windows-msvc`, then the same with `--bin bicraft` ([one after the other](#memory-of-a-release-build)), C runtime linked statically (`-C target-feature=+crt-static` for that target only), icon and version resources required (`BICRAFT_REQUIRE_WINRES=1`) | the same two binaries for `x86_64-unknown-linux-gnu`, on Linux; on Windows with WSL, xtask runs `cargo xtask dist --only linux` there through the `xtask wsl` mechanism, with the Linux-side target dir `~/target/bicraft` (or `$BICRAFT_WSL_TARGET_DIR`, read on the Windows side; `~/` means the WSL home) |
| Package | `bicraft-<version>-windows-x64.zip` | `bicraft-<version>-linux-x64.tar.gz` and `bicraft-<version>-x86_64.AppImage` (below) |
| Smoke test | extracted with Windows' own `tar.exe` | extracted with `tar`; the AppImage run with `--appimage-extract-and-run`, its bundled libraries, and its window when `Xvfb` and Mesa are installed |

On Linux, `cargo xtask dist` builds the Linux archive only (the Windows binaries need MSVC). On
Windows it builds both when WSL is there, and `--only windows` needs no WSL; the Linux archive of a
release comes from the workflow's Linux runner ([below](#github-release-workflow)). On a
Mac it builds the macOS archive of that Mac's architecture (`--only macos`: `aarch64-apple-darwin`
on Apple silicon, `x86_64-apple-darwin` on Intel). The maintainers have no Mac, and Apple's SDK
licence rules out building macOS binaries on other hardware, so the macOS archives are built only
by the release workflow on GitHub's macOS runners ([below](#github-release-workflow)).

Every release `bicraft-cli` embeds the browser app ([interface.md](browser-app.md#building-and-embedding)): `cargo xtask dist`
first runs `cargo xtask webui` (needs the `wasm32-unknown-unknown` target and the wasm-bindgen
CLI of Cargo.lock's version, `BICRAFT_WEBUI_TOOLS`), or takes a bundle with `--webui DIR`,
builds with `BICRAFT_WEBUI_DIR` and `BICRAFT_REQUIRE_WEBUI=1`, and refuses a binary whose
`bicraft-cli build-info` reports `"embedded": false`. It also refuses a `bicraft-cli` or a
`bicraft` whose `--version` does not name the workspace version.

The build uses the `dist` profile of the workspace `Cargo.toml`: the `release` profile (one
codegen unit, symbols stripped) with fat LTO instead of thin. The binaries land in
`<target-dir>/<triple>/dist/`. `--locked` refuses a `Cargo.lock` that does not match the
manifests.

### The paths of the building machine

A program holds the path of each source that can panic, and the crates' sources are under the home folder of whoever builds. `dist` has rustc write neutral places instead (`--remap-path-prefix`, `xtask/src/dist/paths.rs`):
`/cargo`, `/bicraft`, `/build` and `/builder`, in the two programs and in the browser app inside them. It then looks for those folders in what it packs: on Linux one that is left stops it; on Windows and macOS, where the C code of
a crate may still name one, it is told and the release goes on.

`dist` gives rustc its options by `CARGO_ENCODED_RUSTFLAGS`, with those of your own `RUSTFLAGS` first.

### Memory of a release build

The last step of each program, its optimization as a whole, takes one processor and 9 minutes or more, and holds 7.2 GB for
`bicraft-cli` and 8.8 GB for `bicraft` (measured on 2026-12-29, Linux, Rust 1.100, the largest seen of the compiler's process). On a
machine of 16 GB, what a runner of the workflow has, both at once were killed; `dist` builds one after the other, with the
features of both so that the crates they share are compiled once. A machine of 12 GB should do (estimated).

## What is inside

Each archive holds one folder, `bicraft-<version>-<os>-<arch>/` (`windows-x64`, `linux-x64`,
`macos-arm64`, `macos-x64`).

**Windows** (`bicraft-<version>-windows-x64.zip`), everything at the top of that folder:

| File | |
|---|---|
| `bicraft.exe` | the desktop app (a Windows GUI program; `bicraft.exe --register` adds a Start menu entry and Open with, for the current user) |
| `bicraft-cli.exe` | the CLI and MCP server |
| `install.ps1` | from `packaging/windows/`: copies both programs to `%LOCALAPPDATA%\bicraft\bin` (or `-Destination DIR`), runs `bicraft-cli.exe --version`, and prints how to add the folder to `PATH` and register the MCP server. It never changes `PATH`, the registry or client configurations, and does not run `--register`. |
| `README.md` | generated: version line, requirements, contents, install, MCP client configuration, checksum check |
| `docs/mcp.md`, `docs/commands.md` | the pages for agents ([mcp.md](../agents/mcp.md), [commands.md](../agents/commands.md)); a link to a page that is not in the archive leads to this version in the public repository |
| `visuals/` | BIcraft's Power BI visuals (below) |
| `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`, `THIRD_PARTY_NOTICES.md`, `licenses/`, `THIRD_PARTY_CRATES.md` | the licences and notices (below) |

**Windows, portable** (`bicraft-<version>-windows-x64-portable.zip`, built by `release.yml`
only): the same files plus an empty `portable` next to the programs, so they keep their
settings, journals and cache in a `data` folder beside them ([interface.md](interface.md#where-settings-live)).
It is listed in `SHA256SUMS` with the other archives.

**Bill of materials** (`bicraft-<version>.cdx.json`, built by `release.yml` only): the CycloneDX
1.5 SBOM of `bicraft` and `bicraft-cli` that `cargo xtask sbom` writes from the tagged tree, dated
by its commit ([checks.md](checks.md#assets-and-dependencies)); listed in `SHA256SUMS` too.

**Linux** (`bicraft-<version>-linux-x64.tar.gz`), laid out as an installation prefix:

| File | |
|---|---|
| `bin/bicraft` | the desktop app |
| `bin/bicraft-cli` | the CLI and MCP server |
| `install.sh` | from `packaging/linux/`: copies `bin/` and `share/` under a prefix (default `~/.local`, or its first argument), writes the menu entry with the app's absolute path, refreshes that prefix's MIME and menu caches when `update-mime-database` and `update-desktop-database` are installed, runs `bicraft-cli --version`, and prints how to add `PREFIX/bin` to `PATH` and register the MCP server. It never changes `PATH`, shell profiles, default applications or client configurations. |
| `share/applications/io.github.digorpeptra.bicraft.desktop` | the menu entry (`packaging/linux/bicraft.desktop`): `Exec=bicraft %f`, the three file types below |
| `share/icons/hicolor/<size>/apps/io.github.digorpeptra.bicraft.png` | the app icon at 16, 24, 32, 48, 64, 128 and 256 px, drawn by `dist` from `assets/logo/bicraft-icon.svg`, at 16 and 24 px from `bicraft-icon-small.svg` (as the icon the Windows executable embeds); `scalable/apps/io.github.digorpeptra.bicraft.svg` is the first file |
| `share/mime/packages/io.github.digorpeptra.bicraft.xml` | the file types the app opens (`packaging/linux/bicraft-mime.xml`): `application/x-pbix` (`*.pbix`, a ZIP), `application/x-pbit` (`*.pbit`, a ZIP), `application/x-pbip` (`*.pbip`, JSON) |
| `share/metainfo/io.github.digorpeptra.bicraft.metainfo.xml` | the AppStream metadata (`packaging/linux/bicraft.metainfo.xml`, the release version filled in by `dist`) |
| `share/doc/bicraft/` | `README.md` (generated, as on Windows), `mcp.md` and `commands.md` (as on Windows), `LICENSE-MIT`, `LICENSE-APACHE`, `NOTICE`, `THIRD_PARTY_NOTICES.md`, `licenses/`, `THIRD_PARTY_CRATES.md` |
| `share/bicraft/visuals/` | BIcraft's Power BI visuals (below) |

`io.github.digorpeptra.bicraft` is the app's freedesktop id, after the public repository
github.com/digorpeptra/BIcraft. The desktop app gives its window the same id (the Wayland app id
and the X11 class, `DESKTOP_ID` in `apps/bicraft-desktop/src/register.rs`), so the desktop
matches the window with its menu entry and icon; on Windows the window keeps the
AppUserModelID `BIcraft.Desktop` of its Start menu shortcut.

**Linux AppImage** (`bicraft-<version>-x86_64.AppImage`): the Linux archive's `bin/` and `share/`
under `usr/` of an AppDir, without `install.sh`, with `AppRun` (`packaging/linux/AppRun`), the menu
entry and the 256 px icon at its top (also as `.DirIcon`), the X11 and Wayland client libraries a
minimal machine may lack under `usr/lib/bicraft/` with a second entry for the app (stored once), and
the licences of the runtime and of those libraries in `usr/share/doc/bicraft/licenses/`; a gzip SquashFS image behind AppImage's type 2
runtime (release `20251108`, downloaded once by `curl` into `<target-dir>/appimage/`, SHA-256
checked, as are the nine Ubuntu packages of the libraries). The same files give the same bytes. It is
listed in `SHA256SUMS`; the runtime and each library are components of the bill of materials. The
smoke test needs the system's libX11 (`libx11-6`) to load them, and for the window, skipped without
`Xvfb`, also `xvfb`, `libx11-xcb1`, `libegl1` and `libgl1-mesa-dri`. How `AppRun` picks the program, the libraries and the FUSE fallback:
[interface.md](interface.md#linux-and-the-appimage).

**macOS** (`bicraft-<version>-macos-arm64.tar.gz`, `bicraft-<version>-macos-x64.tar.gz`): the
`BIcraft.app` (below), `bin/bicraft`, a link to its program, `bin/bicraft-cli`, `share/doc/bicraft/`
and `share/bicraft/visuals/`, and `install.sh` from `packaging/macos/`, which copies the application to
`~/Applications` and the rest under `~/.local` (or all of it under the prefix it is given), runs `bicraft-cli --version` and prints how to add
`PREFIX/bin` to `PATH`. The binaries are not signed with a Developer ID nor notarized (there is no Apple developer account); the README in
the archive says how to allow their first run (`xattr -dr com.apple.quarantine .` in the extracted
folder, or System Settings › Privacy & Security › Open Anyway).

**The macOS application** (`xtask/src/dist/macapp.rs`): `Info.plist`, the program and its icon (`bicraft.icns`, drawn from the same pictures as the others). On a Mac, `dist` closes the bundle with a signature that names nobody
(`codesign --sign -`), without which macOS calls a downloaded application damaged and offers no way to open it; where `codesign` fails, the release goes on without it and says so. The bundle declares no file type: macOS gives a
double-clicked file to an application by an event that winit does not pass on, so the app would open without the file.

Common to all:

- **Visuals.** BIcraft's nineteen Power BI visuals as `.pbiviz` files (ROADMAP M12.5), written
  by the release `bicraft-cli visual export --all` while the archive is made, for Desktop's
  Import a visual from a file and for organizational visuals; their README lists them and says
  where their TypeScript sources are in this repository (`crates/engine/src/spec_visual/`,
  `bvis/`, `chart_pack/`, `visual_runtime/`). Not published on the Microsoft Marketplace
  (AppSource) or the Microsoft Store, by the maintainers' decision of 2026-11-23.
- **The visuals on their own.** With the Linux archive, `dist` also writes each visual next to it as
  `BIcraft-<Name>.pbiviz` (`BIcraft-Venn.pbiviz`), the same bytes as in the archives, and
  `BIcraft-visuals.zip`, all of them with the two licence files. The names carry no version, so the links of
  [visuals.md](../visuals.md) (`releases/latest/download/<file>`) lead to the latest release. The
  bytes do not depend on the system, so one run writes them. They work once `release.yml`
  attaches the `.pbiviz` files (G289).
- **Licences and notices.** `LICENSE-MIT`, `LICENSE-APACHE` and `NOTICE` are BIcraft's license
  and required notices; `THIRD_PARTY_NOTICES.md` describes the data bundled in the binaries
  (this repository's file) and `licenses/` holds their license files (XPress9 port, fonts, PBIR
  schemas, report theme schema, best-practice rules, CLDR, each with its `SOURCE.txt` where the
  repository has one). `THIRD_PARTY_CRATES.md` is generated: every third-party Rust crate
  compiled into either program, with version, license expression, repository, and the license
  files the crate ships, each distinct text printed once.

`THIRD_PARTY_CRATES.md` is computed from `cargo metadata --locked --filter-platform <target>`:
the resolved graphs from `bicraft-cli` and `bicraft-desktop` following normal and build edges
(dev-dependencies are not shipped), merged, so the Windows and Linux lists differ by their
platform crates. The license texts are read from each crate's folder in the cargo registry.

Archives are byte-stable for the same inputs: entries in a fixed order, timestamps fixed at
1980-01-01, no owner names, executables mode 755.

## Updates of the AppImage

`cargo xtask dist --updates` writes in the AppImage where its next version is (`.upd_info`: the latest release of the public repository) and, beside it, `bicraft-<version>-x86_64.AppImage.zsync`, by which a tool such as
AppImageUpdate downloads only what changed (`xtask/src/dist/updates.rs`). It is an option because the two go together: an AppImage that names a file the release does not hold would offer updates that fail. `release.yml` uses
it and attaches `*.AppImage.zsync`, with its line in `SHA256SUMS`.

## Checksums

`SHA256SUMS` sits next to the archives, one `<sha256>  <file>` line per archive of the version
and per download of the visuals (the format of `sha256sum`). It is rewritten after each `dist` run from the archives present.

```sh
sha256sum -c --ignore-missing SHA256SUMS                                   # Linux
shasum -a 256 -c --ignore-missing SHA256SUMS                               # macOS
Get-FileHash .\bicraft-0.2.0-windows-x64.zip -Algorithm SHA256            # Windows
```

## Samples for the next versions

Once a version is out, its own binary makes the files the next ones are tested on: a folder in
`crates/engine/tests/vectors/older-versions`, as its `SOURCE.txt` says.

## Smoke test

Unless `--no-smoke`, each archive is extracted into `<out>/.smoke-<os>-<arch>/` and checked from
there; the folder is removed when every check passes and kept otherwise:

1. `bicraft-cli --version` prints `bicraft-cli <version>` (and the commit), `bicraft --version`
   prints `bicraft <version>`.
2. `bicraft-cli new-project` writes a PBIP project and `bicraft-cli validate-model` reports it
   valid.
3. `bicraft PROJECT.pbip --render app.png --size 800x500`: the desktop app opens that project and
   draws its whole window offscreen (no window, no GPU, no display) into a PNG.
4. `bicraft-cli mcp`: `initialize` answers with `serverInfo` `bicraft` and the version,
   `tools/list` lists the tools, and the server exits when stdin closes.
5. The install script installs into a scratch folder (never the real `%LOCALAPPDATA%\bicraft\bin`
   or `~/.local`), and both installed programs run. On Linux, the installed menu entry runs the
   installed app by its absolute path, and the icon, the MIME package, the metainfo file, the
   README and the visuals are in place; on macOS, the README and the visuals are.
6. The visuals folder holds its README and `.pbiviz` packages (ZIP files).

## GitHub release workflow

`.github/workflows/release.yml` runs on a pushed `v*` tag (or by hand for an existing tag). One
job per archive runs `cargo xtask dist --only windows|linux|macos --out "$RUNNER_TEMP/dist"`, so CI
and a local release build, package and smoke-test the same archives:

- **windows** on `windows-latest` (MSVC);
- **linux** on `ubuntu-22.04`, so the binaries need only the glibc of that release (2.35) or
  older (2.34, [below](#binary-sizes-and-portability)); `x86_64-unknown-linux-gnu` needs no system development package: the window libraries
  (Wayland, X11, xkbcommon) and the graphics drivers (Vulkan, OpenGL) are loaded at run time, and
  the file dialog talks to the XDG desktop portal over D-Bus in Rust;
- **macos** twice: on `macos-latest` (Apple silicon, `aarch64-apple-darwin`) and on
  `macos-15-intel` (Intel, `x86_64-apple-darwin`; GitHub's Intel macOS label, to drop when GitHub
  retires it). These are the only builds of the macOS archives; nobody has run them on a Mac by
  hand.

Each job installs the stable toolchain with the target and `wasm32-unknown-unknown`, then the
wasm-bindgen CLI of Cargo.lock's version, which `dist` finds through `BICRAFT_WEBUI_TOOLS`, and
checks that the archive carries the tag's version; the Windows job also writes the portable
archive, and the Linux job uploads the AppImage `dist` writes next to its archive. The release job
collects the five archives and the AppImage, writes the bill of materials and `SHA256SUMS` and
creates a **draft** release for the tag; a maintainer publishes it.

## crates.io

Nothing is published there yet. `bicraft-cli` and the 43 library crates it uses are publishable to crates.io, all at the
workspace version (the internal dependencies in the workspace `Cargo.toml` carry it next to
their `path`; move both together). `bicraft-desktop`, `bicraft-ui`, `bicraft-web`, `xtask` and
`fuzz/` set `publish = false`, and no published crate depends on them. Packages leave out
`tests/` and `testdata/` (workspace `exclude`); third-party licence files sit next to the
material they cover inside each crate, and `bicraft-engine` keeps copies of the files
`about.licenses` embeds under `crates/engine/about/` (`cargo xtask docs` checks they match).

A maintainer publishes, from a clean `main` at the release commit, after the gate:

```sh
cargo publish --workspace --dry-run --exclude bicraft-desktop --exclude bicraft-ui \
  --exclude bicraft-web --exclude xtask     # packages and builds each crate against the others
cargo publish --workspace --exclude bicraft-desktop --exclude bicraft-ui \
  --exclude bicraft-web --exclude xtask     # needs a crates.io token; cargo 1.90 or later
```

Cargo publishes in dependency order: `env`, `http`, `locale`, `mem`, `mlang`, `model`,
`parquet`, `report`, `tsbuild`, `versions`, `xpress8`, then `abf`, `auth`, `dax`, `layout`, `opc`,
`pbir`, `render`, `scan`, `sqlite`, `tmdl`, `tmsl`, `vertipaq`, `visuals`, `xpress9`, then
`bpa`, `controller`, `data`, `diff`, `metadata`, `pbip`, `pbixwriter`, `powerpivot`, `view`,
then `databricks`, `mysql`, `pbix`, `postgres`, `snowflake`, `sqlserver`, `webdata`, then `engine`, `mcp`, `cli`
(each `bicraft-`). A run stopped half way resumes with `-p` on the crates not yet published; a
published version cannot be replaced, only yanked. A `bicraft-cli` built from crates.io has no
browser app (`/app/` says so: `BICRAFT_WEBUI_DIR` is unset) and normally no commit in `--version`; the
test-only `fake-server` feature of `bicraft-sqlserver` needs the repository's `testdata/`.

## Changelog

[CHANGELOG.md](../../CHANGELOG.md) at the root lists the notable changes by release, in the Keep a
Changelog form. Changes land under `[Unreleased]`. A release moves that section into a new
`[X.Y.Z] - YYYY-MM-DD` section (the tag's version and the day it is published), starts an empty
`[Unreleased]` above it, updates the compare links at the bottom, and takes the GitHub release
notes from that section, after the ten lines and the situations of `docs/releases/X.Y.Z.md` when there is one
([0.16.0](../releases/0.16.0.md), [0.16.1](../releases/0.16.1.md), [0.16.2](../releases/0.16.2.md), [0.16.3](../releases/0.16.3.md)). Figures there are BIcraft's own, never Desktop's.

## Version and commit

`apps/bicraft-cli/build.rs` reads the commit from `.git` (no `git` process: git refuses a
checkout owned by another user, as in a container) and `bicraft-cli --version` prints
`bicraft-cli 0.2.0 (commit 0123456789ab)`. `BICRAFT_GIT_COMMIT` overrides it, for a build from a
source archive; without `.git` and the variable the line is `bicraft-cli 0.2.0`. The desktop app
prints `bicraft 0.2.0`. The MCP `serverInfo` is `bicraft` with the plain version.

## Binary sizes and portability

Measured on 2026-11-28 (version 0.1.0, `dist` profile, the archives of a local `cargo xtask dist`;
the Linux build in WSL Ubuntu with glibc 2.43):

| | Windows x64 | Linux x64 |
|---|---|---|
| `bicraft-cli` | 69.4 MB (static CRT) | 58.1 MB |
| `bicraft` (desktop app) | 80.6 MB (static CRT) | 70.2 MB |
| archive | 58.7 MB (`.zip`) | 57.7 MB (`.tar.gz`) |

Both Linux binaries name only `libc.so.6`, `libm.so.6` and `libgcc_s.so.1` as shared libraries
(`readelf -d`). On 2026-10-15 the CLI alone was 22.0 MB (Linux, musl) and 25.9 MB (Windows) in the
`dist` profile; the bundled fonts, the browser app and the visuals added since account for most of
the growth (estimated, not measured file by file).


**Windows.** With the static CRT the binaries import only system DLLs (on 2026-10-15 the CLI imported `KERNEL32`, `ntdll`, `WS2_32`,
`bcryptprimitives` and `api-ms-win-core-synch`; the desktop app's imports have not been listed); without it, they also need `VCRUNTIME140.dll` and the UCRT forwarders, which a
fresh Windows may lack.

**Linux.** The archive is built for `x86_64-unknown-linux-gnu`: both binaries link glibc
dynamically, as DeckCraft's do. `dist` reads the highest `GLIBC_x.y` symbol version the binaries
name and writes it into the archive's README as the oldest glibc they run on; musl-based
distributions (Alpine) are not supported. The release promises glibc 2.34 or later, that of Red Hat Enterprise Linux 9. Built on
Ubuntu 22.04 (2.35), as the release workflow does, the programs ask for 2.35 for `hypot` and `hypotf` alone, which got a new version there when they stopped calling an
error handler; `dist` writes the version before it in the program's table, which every later glibc has. It refuses programs, and AppImage
libraries, that need a newer one (`xtask/src/dist/glibc.rs`). `--any-glibc` accepts them, for an archive of your
own; the build in WSL passes it. A local `dist` on a newer Ubuntu needs that Ubuntu's glibc or close to it (single
precision math such as `atan2f` and `acosf` got new symbol versions in glibc 2.43, and the linker
binds the newest one). Until 2026-11-27 the Linux archive held only a static musl CLI; the
container image still builds its own static musl `bicraft-cli` ([kubernetes.md](kubernetes.md)).

The desktop app needs a graphical session at run time: Wayland or X11 with libxkbcommon, and a
Vulkan or OpenGL (EGL) driver, which it loads when it starts; any desktop distribution has them.
What Debian, Ubuntu, Fedora, Arch and Alpine need, and what was run on them:
[interface.md](interface.md#what-each-distribution-needs).

## Not done

- No Linux arm64 archive.
- macOS: built and smoke-tested on GitHub's runners; by hand, only the Intel command-line tool
  has run on a Mac (the desktop app needs macOS 11 and has not); not signed nor notarized, no
  Homebrew formula (gap G133).
- No code signing of the Windows binaries (SmartScreen may warn on first run).
- No distribution package (`.deb`, `.rpm`, Flatpak): the Linux archive and its `install.sh` only.
