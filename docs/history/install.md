# Installing BIcraft

Archives are on the [releases page](https://github.com/digorpeptra/BIcraft/releases), with
`SHA256SUMS` and a CycloneDX bill of materials (`bicraft-<version>.cdx.json`). Each holds both
programs: `bicraft`, the desktop app, and `bicraft-cli`, the command-line tool and MCP server.
What each release brought is in the [changelog](../../CHANGELOG.md).

| Platform | Archive | Holds |
|---|---|---|
| Windows x64 (Windows 10 or later) | `bicraft-0.16.2-windows-x64.zip` | `bicraft.exe`, `bicraft-cli.exe` and `install.ps1` at the top; the README, `docs/dev/mcp.md`, the visuals, the licences and the notices |
| Linux x64 (glibc) | `bicraft-0.16.2-linux-x64.tar.gz` | `bin/bicraft`, `bin/bicraft-cli` and `install.sh`; under `share/`, the menu entry, icons, file types (.pbix, .pbit, .pbip) and AppStream metadata of the app, the README, the MCP reference, the licences and the notices (`share/doc/bicraft/`) and the visuals (`share/bicraft/visuals/`) |
| Linux x64 (glibc), no install | `bicraft-0.16.2-x86_64.AppImage` | the Linux archive's two programs, menu entry and icons in one file that runs as it is (see below) |
| macOS, Apple silicon or Intel | `bicraft-0.16.2-macos-arm64.tar.gz`, `bicraft-0.16.2-macos-x64.tar.gz` | `bin/bicraft`, `bin/bicraft-cli` and `install.sh`; the README, the MCP reference, the licences and the notices (`share/doc/bicraft/`) and the visuals (`share/bicraft/visuals/`) |

Both run from the extracted folder. `install.ps1` copies the two programs to
`%LOCALAPPDATA%\bicraft\bin`; `install.sh` copies `bin/` and `share/` under `~/.local` (or a
prefix you give), so the app gets its menu entry and file types. Neither changes `PATH`, the
registry, default applications or client configurations. BIcraft's nineteen Power BI visuals come
as `.pbiviz` files in each archive.

**Portable mode** (a USB stick, a shared folder): put an empty file named `portable` next to
`bicraft` and `bicraft-cli` (the Windows `-portable.zip` archive already has it). Both programs then keep their settings and recovery journals in a `data` folder beside them (`data/config`,
`data/state`) instead of the user's profile, so the copy carries its settings from
one machine to the next. Rows and sums of your data are not kept there from one session to the next, unless a
variable names a folder for them ([where settings live](../desktop.md#where-settings-live)). The start screen says so, and `bicraft-cli folders` prints the folders in
use. On a read-only medium the programs fall back to the user's folders and say why. Sign-ins
stay in the user's credential store (Windows) or folder, never on the stick
([docs/desktop.md](../desktop.md#where-settings-live)).

The Linux programs are linked against glibc (dynamically, built on Ubuntu 22.04); the archive's
README states the oldest glibc they need. The desktop app needs a graphical session (Wayland or
X11) and a Vulkan or OpenGL driver. It has been built and checked on Ubuntu (its offscreen
render of a project, `bicraft FILE --render`) and its window under Xvfb, but not yet run in a full
Linux desktop session. When a library of the window is missing, it names the package to install.

**Chinese, Japanese and Korean text** is drawn with a font of the computer (of the server for the browser app):
BIcraft carries none, which would weigh 15 to 20 MB. On a Linux or a container without one, install Noto Sans CJK
(`fonts-noto-cjk` on Debian and Ubuntu) or give a folder with `--font-dir` (`BICRAFT_FONT_DIRS` for the desktop app); without it these characters are boxes, and BIcraft says so.

**AppImage (Linux, from v0.9.0).** `bicraft-<version>-x86_64.AppImage`, next to the Linux
archive, is the same two programs and desktop files in one file that runs without installing:

```sh
chmod +x bicraft-0.16.2-x86_64.AppImage
./bicraft-0.16.2-x86_64.AppImage Sales.pbix        # the desktop app
./bicraft-0.16.2-x86_64.AppImage cli --version     # the CLI: `cli` first, or a link named bicraft-cli
```

It mounts itself with FUSE (`fusermount3` or `fusermount`, from the `fuse3` or `fuse` package).
Where FUSE is missing (containers, some minimal installs), add `--appimage-extract-and-run` as the
first argument: it extracts to a temporary folder and runs from there. It carries the window
libraries a minimal system may lack (libxkbcommon, libXcursor and others); like the
archive, it needs the same glibc, graphical session and driver. It is not signed: check it against `SHA256SUMS`. Linux on arm64 has no archive
nor AppImage.

**macOS.** The desktop app needs macOS 11 (Big Sur) or later: it links a system library that
macOS 11 added (`UniformTypeIdentifiers`), and on an older release it stops at launch with a
"Library not loaded" error. The command-line tool also runs on older releases: the Intel
archive's `bicraft-cli` ran on macOS 10.12. Apart from that run and the desktop app's offscreen
render on macOS 11, the macOS archives are built and smoke-tested on GitHub's macOS runners only;
the desktop app's window has not opened on a Mac by hand yet. They
are not signed with an Apple Developer ID nor notarized, so
macOS (Gatekeeper) refuses the first run of a downloaded program. Allow it once, either way:

- in Terminal, in the extracted folder: `xattr -dr com.apple.quarantine .` (removes the download
  mark from every file);
- or run `bin/bicraft-cli --version`, open System Settings › Privacy & Security, click Open
  Anyway, and run it again (the same for `bin/bicraft`); before macOS 15, a right click › Open on
  the file in Finder does the same.

`install.sh` copies `bin/` and `share/` under `~/.local` (or a prefix you give). There is no
`.app` bundle yet: start the desktop app from Terminal (`bicraft Sales.pbix`). When the
graphics card is one wgpu cannot use (seen on a 2014 Intel Mac: `WGPU error: Parent device is
lost`), the app starts again with OpenGL by itself; `bicraft --renderer gl` (or
`BICRAFT_RENDERER=gl`) asks for OpenGL from the start.

The archives are built by `cargo xtask dist`, locally or by the GitHub workflow
`.github/workflows/release.yml` for a `v*` tag; [docs/dev/releasing.md](../dev/releasing.md) describes
both. You can also build from source, as in [the README](../../README.md#documentation).

**From crates.io.** Not published yet. Once it is, the command-line tool and MCP server will also
install with Cargo (Rust 1.95 or newer):

```sh
cargo install bicraft-cli
```

Only `bicraft-cli` and the library crates it uses are published; the desktop app is not. A
`bicraft-cli` built from crates.io has no browser app (its `/app/` page says so) and usually no
commit in `--version`; use a release archive for the desktop app and the browser app
([docs/dev/releasing.md](../dev/releasing.md#cratesio)).
