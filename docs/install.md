# Installing BIcraft

Nothing to install: download a file, extract it, run `bicraft`.

- [Download](#download)
- [Windows](#windows)
- [macOS](#macos)
- [Linux](#linux)
- [Keep everything in one folder](#keep-everything-in-one-folder)
- [The command line](#the-command-line)
- [If it does not start](#if-it-does-not-start)
- [Update or remove it](#update-or-remove-it)

## Download

From the [releases page](https://github.com/digorpeptra/BIcraft/releases):

| Your computer | File |
|---|---|
| Windows 10 or later | `bicraft-0.16.2-windows-x64.zip` |
| Mac with an Apple chip, macOS 11 or later | `bicraft-0.16.2-macos-arm64.tar.gz` |
| Mac with an Intel processor, macOS 11 or later | `bicraft-0.16.2-macos-x64.tar.gz` |
| Linux, in one file | `bicraft-0.16.2-x86_64.AppImage` |
| Linux, with a menu entry | `bicraft-0.16.2-linux-x64.tar.gz` |

The macOS files can come a few days after the others. Each file holds two programs: `bicraft`, the app, and
`bicraft-cli`, the command line and the server for AI agents. `SHA256SUMS`, on the same page, lets you check a
download.

## Windows

1. Extract the `.zip` into a folder that will stay.
2. Double-click `bicraft.exe`. The programs are not signed yet, so Windows may show a warning: choose to run it anyway if
   you downloaded it from the page above.
3. To have it in the Start menu and in "Open with", run `bicraft.exe --register` once. Power BI Desktop stays the
   program that opens `.pbix` files.

`install.ps1` copies the two programs to `%LOCALAPPDATA%\bicraft\bin`, if you prefer.

## macOS

The programs are not signed, so macOS refuses them the first time. In Terminal:

```sh
tar xzf bicraft-0.16.2-macos-arm64.tar.gz
cd bicraft-0.16.2-macos-arm64
xattr -dr com.apple.quarantine .
./install.sh
```

The third line tells macOS that you trust this folder. The last one puts **BIcraft** in the Applications folder of your
account, where Launchpad and Spotlight find it, and `bicraft-cli` under `~/.local`.

Without Terminal: open the archive, drag `BIcraft.app` to Applications and open it; macOS refuses, then **System
Settings › Privacy & Security › Open Anyway** lets it start.

To open a report, drop it on the window or use **File › Open**: a double click on it in Finder does not bring it to
BIcraft yet.

## Linux

The AppImage runs as it is:

```sh
chmod +x bicraft-0.16.2-x86_64.AppImage
./bicraft-0.16.2-x86_64.AppImage Sales.pbix
```

The archive adds a menu entry and the file types, under `~/.local`:

```sh
tar xzf bicraft-0.16.2-linux-x64.tar.gz
cd bicraft-0.16.2-linux-x64
./install.sh
```

Both need glibc 2.34 or later (Ubuntu 22.04, Debian 12 or Red Hat Enterprise Linux 9 and newer, for instance), a graphical session, and a Vulkan or OpenGL
driver.

## Keep everything in one folder

For a USB stick or a shared folder, take `bicraft-0.16.2-windows-x64-portable.zip`, or put an empty file named `portable`
beside the programs. The settings then stay in a `data` folder there. The accounts of your data sources do not: they
stay on the computer.

## The command line

`bicraft-cli` is beside the app. To type its name from anywhere, add its folder to your `PATH`; nothing does it for
you. With the AppImage, write `cli` first:

```sh
./bicraft-0.16.2-x86_64.AppImage cli --version
```

## If it does not start

| What you see | Do |
|---|---|
| A blank or broken window | `bicraft --renderer gl` |
| The AppImage speaks of FUSE | `./bicraft-0.16.2-x86_64.AppImage --appimage-extract-and-run` |
| Linux: a box that names a missing library or graphics driver | install the package it names |
| Chinese, Japanese or Korean text as boxes | install a font that has it, such as Noto Sans CJK (`fonts-noto-cjk` on Debian and Ubuntu), or name its folder in `BICRAFT_FONT_DIRS`; [in a container](server/kubernetes.md#the-image) |
| macOS: "Library not loaded" | the app needs macOS 11 or later; the Intel `bicraft-cli` has also run on macOS 10.12 |

## Update or remove it

To update, replace the folder by the new one: your settings are [elsewhere](desktop.md#where-settings-live). To remove
it, delete the folder, and on a Mac `BIcraft.app` in Applications; on Windows, run `bicraft.exe --unregister` first if you had registered it.

BIcraft can also be [built from source](../README.md#documentation). What each file holds and how it is made:
[releasing](dev/releasing.md#what-is-inside).
